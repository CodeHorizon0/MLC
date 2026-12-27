# MLC

MLC runs Python, JavaScript, TypeScript and Lua scripts from Rust. You can use the `kernel-core-demo` command to try a script, then call the same file from your application through the `kernel_core` crate.

Each call starts a separate process. Rust supplies source files on demand, enforces resource limits and collects the output. Globals and loaded modules disappear when the process exits. For a task like log analysis, pass a batch of records through one script to pay the startup cost once.

## Run a script

Build with Rust 1.97.1 or later and a C compiler. On Windows x64, use the MSVC Rust toolchain with Visual Studio C++ Build Tools. On Linux x86-64, use GCC or Clang and a kernel with seccomp-BPF and `close_range` support for `CLOSE_RANGE_CLOEXEC`.

From the repository root, run the TypeScript example. Cargo builds the required engines, so you can try this without installing Node.js, npm or Python.

```sh
cargo run --release --locked -- run examples/ts_app/main.ts
```

[main.ts](examples/ts_app/main.ts) asks for 23 torches. [helpers.ts](examples/ts_app/helpers.ts) works backwards through the recipes, checks the inventory and rounds each recipe up to a whole batch. Four pieces of coal are available. The script adds the two missing pieces and runs the plan again.

```text
Craft plan | 23 torch
Restock: {"coal":2}
  1. 1x plank -> 4
  2. 2x stick -> 8
  3. 6x torch -> 24
Delivered: 23 | spare: 1 torch
```

After the build, you can invoke `target/release/kernel-core-demo` directly (add `.exe` on Windows). The CLI selects the language by file extension. You can omit `run` for files. Use `eval` to supply the language and source directly.

```sh
cargo run --release --locked -- examples/lua_app/main.lua
cargo run --release --locked -- eval js "console.log(6 * 7)"
cargo run --release --locked -- eval ts "const n: number = 6; console.log(n * 7)"
cargo run --release --locked -- eval lua "print(6 * 7)"
```

### Python setup

Python scripts require a full CPython 3.12 or 3.13 installation with the standard library, including `ctypes` on Linux. The CLI searches absolute directories on `PATH`. To select a specific interpreter, set `MLC_PYTHON` to its absolute path.

On Windows, point to the base installation containing the Python DLL and `Lib` directory. A virtual environment launcher or Microsoft Store alias will fail. Adjust the path below for your installation.

```powershell
$env:MLC_PYTHON = "C:\Python313\python.exe"
cargo run --release --locked -- eval python "print(6 * 7)"
```

## Run all four examples

```sh
cargo run --release --locked
```

Each heading shows the language, elapsed time and files loaded during that run. Running a single file skips the heading.

| Example | What it does | Expected result |
| --- | --- | --- |
| [Python](examples/python_app/main.py) | Groups HTTP log entries by route and calculates p50 and p95 latency | 10 requests, 2 server errors and 1 malformed line |
| [JavaScript](examples/js_app/main.js) | Retries simulated status checks and finds a server with room for a group | 6 players join Survival, 50 enter the queue |
| [TypeScript](examples/ts_app/main.ts) | Expands a crafting recipe using the available stock | 2 extra pieces of coal, 1 spare torch |
| [Lua](examples/lua_app/main.lua) | Searches an 8x8 maze while tracking whether the player has the door key | Shortest path of 25 moves |

The HTTP 500 and 503 responses and `Arena offline: timeout` come from the sample data. Neither example contacts a server. If a script actually fails, the CLI runs the remaining examples, lists the failed languages under `Failed demos` and exits with code 1.

## Call MLC from Rust

Build the companion executable for JavaScript, TypeScript and Lua. Adding the crate as a dependency alone does not build this executable.

```sh
cargo build --release --locked --bin kernel-core-demo
```

Save the following as `examples/run_script.rs` in this repository and run `cargo run --release --locked --example run_script` from the repository root.

```rust
use kernel_core::{Kernel, KernelConfig, KernelResult, Language, RunRequest};
use std::time::Duration;

fn main() -> KernelResult<()> {
    let kernel = Kernel::new(KernelConfig {
        base_dir: "examples".into(),
        timeout: Duration::from_secs(2),
        ..KernelConfig::default()
    })?;

    let plan = kernel.run(RunRequest::path(Language::Ts, "ts_app/main.ts"))?;
    assert_eq!(plan.discovered_modules, ["helpers.ts", "main.ts"]);
    print!("{}", plan.stdout);

    let result = kernel.run(RunRequest::code(Language::Lua, "print(6 * 7)"))?;
    assert_eq!(result.stdout, "42\n");
    Ok(())
}
```

`Kernel::run` blocks until the call finishes. On success, `RunReport` contains `stdout`, `stderr`, `elapsed`, `language`, `entry_path` and a sorted list of requested sources in `discovered_modules`. A failed call returns `KernelError`, for example `KernelError::Busy` when all worker slots are in use.

For a separate application with an MLC checkout in a sibling directory named `MLC`, add this dependency to the application's `Cargo.toml`.

```toml
[dependencies]
kernel_core = { path = "../MLC" }
```

Copy `target/release/kernel-core-demo` (`.exe` on Windows) next to your application binary or set `KernelConfig.worker_executable` to its absolute path. Python uses `KernelConfig.python_executable` or searches `PATH`. Only the CLI reads `MLC_PYTHON`.

## Imports and file access

Choose the entry file in your Rust application. The shortcuts `run_python`, `run_js`, `run_ts` and `run_lua` treat a single line ending in a supported extension as a path. Use `RunRequest::code` for user-supplied text so a string like `main.py` cannot select a file.

- `base_dir` bounds the project's files. A request can set a `working_dir` inside it.
- Local imports stay within the entry file's directory and its subdirectories. For example, `ts_app/main.ts` can import `./helpers` but cannot reach `../js_app/cluster.js`.
- Inline code cannot load local files by default. Set `allow_inline_modules` to `true` only if the script may read matching sources under `working_dir` or, by default, `base_dir`.
- Use UTF-8 source files. MLC rejects symbolic links and files with multiple hard links. It caches the first read of each source for the rest of the call.

| Language | Runtime | Module support |
| --- | --- | --- |
| Python | CPython in isolated mode | Local `.py` files, packages with `__init__.py` and selected modules such as `json`, `math`, `re` and `collections` |
| JavaScript | QuickJS via `rquickjs` | Relative ES imports, `.js`, `.mjs`, dynamic `import()` and top-level `await` |
| TypeScript | Oxc and QuickJS | `.ts`, `.mts`, JavaScript modules, extensionless imports and `index.ts` |
| Lua | Lua 5.5 via `mlua` | `require("pkg.tools")` looks for `pkg/tools.lua`, `pkg/tools/init.lua` or `pkg/tools/__init__.lua` |

Oxc transpiles TypeScript without checking types. Run your type checker separately. JavaScript and TypeScript have a console and promises, but no DOM, Node.js APIs, CommonJS or npm resolver.

Lua exposes the base functions and the `math`, `string`, `table`, `utf8` and `coroutine` libraries. Its loader accepts source text only. Python scripts cannot load packages from `site-packages`.

In all four languages, `host.cwd()` returns the virtual root `.` and `host.log(level, message)` writes to stderr. In Python, first use `import host`.

## Limits and isolation

| `KernelConfig` field | Default | Scope |
| --- | --- | --- |
| `timeout` | 3 seconds | Wait for the worker after process creation |
| `memory_bytes` | 256 MiB | Worker virtual memory on Linux or committed memory on Windows |
| `max_output_bytes` | 256 KiB | Separate limits for stdout and stderr |
| `max_source_bytes` | 4 MiB | Entry source and all imported sources combined |
| `max_modules` | 128 | Includes the entry source |
| `max_parallel` | Available parallelism, capped at 4 | Concurrent calls per `Kernel` |

You can share a `Kernel` across threads. MLC has no internal queue. Queue jobs in your application if they need to wait.

Linux uses process resource limits and a seccomp system call allowlist. Windows creates a fresh AppContainer profile and a Job Object for each call. If sandbox setup fails, MLC stops before sending the script.

Keep each project's sources in a separate directory without secrets. Treat script output and error messages as untrusted. For public submissions, run MLC under an unprivileged account inside a separate VM with external network and resource controls. See [SECURITY.md](SECURITY.md) for platform limitations (in Russian).

### Windows startup errors

If you see `CreateProcessW(AppContainer) [Win32 203]` on 0.4.1, rebuild the executable from 0.4.2 and replace any copy deployed beside your application. This version supplies `LOCALAPPDATA` and `SystemRoot` to the worker and looks up missing paths through Windows APIs. If startup still fails, record the first failing operation and Win32 code. Cargo's final exit code only reports that the command failed.

## Tests and latency

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked --bin kernel-core-demo
cargo run --release --locked --example latency
```

[The benchmark](examples/latency.rs) warms up once per language, then reports p50 and p95 for 50 sequential calls that print `42`. Each sample includes process setup and output collection. On Windows, setup includes creating the AppContainer and copying the runtime. Since the timeout starts after launch, `RunReport.elapsed` can exceed `timeout` even for a successful call.

Run `cargo audit` with `cargo-audit` installed to check Rust dependencies. [CHECKS.md](CHECKS.md) records the release checks and measurements (in Russian).

## Migrating from 0.2

Replace `worker_queue_capacity` with application-side queuing and set `max_parallel` to bound concurrent runs. Remove `reuse_runtime_cache` because each call gets a fresh runtime. Move file I/O previously handled by `host.read_text` and `host.write_text` into the Rust application.
