"""Trusted CPython bootstrap. Received on stdin before the entry source."""
import collections
import functools
import importlib.util
import itertools
import json
import math
import operator
import re
import sys
import types

_streams = (sys.stdin, sys.stdout)
_reader, _writer = sys.stdin.buffer, sys.stdout.buffer


def receive():
    size = int.from_bytes(_reader.read(4), "little")
    if size == 0xFFFFFFFF:
        return None
    if size > 64 << 20:
        raise ValueError("invalid frame size")
    data = _reader.read(size)
    if len(data) != size:
        raise EOFError("short frame")
    return data.decode("utf-8-sig")


def message(op, text):
    data = text.encode("utf-8", "backslashreplace")
    _writer.write(op + len(data).to_bytes(4, "little") + data)
    _writer.flush()


def restrict(filters):
    if sys.platform == "win32":
        # The Rust supervisor already launched this interpreter in an AppContainer.
        return
    if not filters or sys.platform != "linux":
        raise RuntimeError("unsupported sandbox")
    import ctypes as c

    class Instruction(c.Structure):
        _fields_ = [("code", c.c_ushort), ("jt", c.c_ubyte),
                    ("jf", c.c_ubyte), ("k", c.c_uint)]

    class Program(c.Structure):
        _fields_ = [("length", c.c_ushort), ("instructions", c.POINTER(Instruction))]

    array = (Instruction * len(filters))(*(Instruction(*row) for row in filters))
    program = Program(len(filters), array)
    prctl = c.CDLL(None, use_errno=True).prctl
    # PR_SET_NO_NEW_PRIVS is set before exec. Refuse to run if filtering fails.
    if prctl(22, 2, c.byref(program), 0, 0) != 0:
        raise OSError(c.get_errno(), "seccomp initialization failed")


class Output:
    encoding = "utf-8"
    errors = "backslashreplace"

    def write(self, text):
        if text:
            message(b"O", text)
        return len(text)

    def isatty(self):
        return False

    def flush(self):
        _writer.flush()


class LocalLoader:
    def __init__(self, path, source):
        self.path, self.source = path, source

    def create_module(self, spec):
        return None

    def exec_module(self, module):
        module.__file__ = self.path
        exec(compile(self.source, self.path, "exec", dont_inherit=True), vars(module))


class LocalFinder:
    def find_spec(self, fullname, path=None, target=None):
        parts = fullname.split(".")
        if not all(p.isidentifier() for p in parts) or len(parts) > 30:
            raise ImportError("invalid module name")
        for suffix, package in (("/__init__.py", True), (".py", False)):
            name = "/".join(parts) + suffix
            message(b"M", name)
            source = receive()
            if source is not None:
                return importlib.util.spec_from_loader(
                    fullname, LocalLoader(name, source), origin=name, is_package=package)
        return None


def audit(event, args):
    if event == "open" or event.startswith(("os.", "socket.", "subprocess.", "ctypes.",
                                            "winreg.", "shutil.", "mmap.", "_winapi.")):
        raise PermissionError("operation disabled by MLC")


header = json.loads(receive())
restrict(header["filter"])
sys.addaudithook(audit)
sys.path.clear()
sys.path_hooks.clear()
sys.path_importer_cache.clear()
sys.meta_path[:] = [LocalFinder()]
for key in list(sys.modules):
    if key in {"os", "posix", "nt", "ctypes", "_ctypes", "_io", "subprocess",
               "socket", "winreg", "_winapi"} or key.startswith("ctypes."):
        sys.modules.pop(key, None)
sys.stdout = sys.__stdout__ = Output()
sys.stdin = sys.__stdin__ = None
host = types.ModuleType("host")
host.cwd = lambda: "."
host.log = lambda level, text: print(f"[host:{level}] {text}", file=sys.stderr)
sys.modules["host"] = host
entry = header["entry"]
sys.argv = [entry]
main = types.ModuleType("__main__")
main.__file__ = entry
sys.modules["__main__"] = main
exec(compile(receive(), entry, "exec", dont_inherit=True), vars(main))
