use kernel_core::{Kernel, KernelConfig, KernelError, Language::*, RunRequest, ScriptInput};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
use tempfile::tempdir;

fn config() -> KernelConfig {
    KernelConfig {
        worker_executable: Some(env!("CARGO_BIN_EXE_kernel-core-demo").into()),
        ..KernelConfig::default()
    }
}
fn at(dir: &Path) -> Kernel {
    Kernel::new(KernelConfig {
        base_dir: dir.into(),
        allow_inline_modules: true,
        ..config()
    })
    .unwrap()
}

#[test]
fn bundled_examples_with_imports() {
    let k = Kernel::new(config()).unwrap();
    let py = k.run_python(r"examples\python_app\main.py").unwrap();
    assert!(py.stdout.contains("10 requests | 2 errors | 1 invalid"));
    assert!(py.stdout.contains("12:03  /map -> HTTP 503"));
    assert!(py.stdout.contains("/map      3   121   430"));
    assert_eq!(py.discovered_modules, ["helpers.py", "main.py"]);
    let lua = k.run_lua(Path::new("./examples/lua_app/main.lua")).unwrap();
    assert!(lua.stdout.contains("Shortest path: 25 moves"));
    assert!(lua.stdout.contains("K.#"));
    assert_eq!(lua.discovered_modules, ["main.lua", "tools.lua"]);
    let path = std::env::current_dir()
        .unwrap()
        .join("examples/js_app/main.js");
    let js = k.run_js(path).unwrap();
    assert_eq!(js.discovered_modules, ["cluster.js", "main.js"]);
    assert!(js.stdout.contains("34/80 | attempts: 2"));
    assert!(js.stdout.contains("offline: timeout"));
    assert!(js.stdout.contains("Party of 6 -> Survival"));
    assert!(js.stdout.contains("Party of 50 -> queue"));
    let ts = k.run_ts("examples/ts_app/main.ts").unwrap();
    assert_eq!(ts.discovered_modules, ["helpers.ts", "main.ts"]);
    assert!(ts.stdout.contains(r#"Restock: {"coal":2}"#));
    assert!(ts.stdout.contains("Delivered: 23 | spare: 1 torch"));
}
#[test]
fn inline_all_languages_and_no_files() {
    let dir = tempdir().unwrap();
    let k = at(dir.path());
    for (lang, code) in [
        (Python, "print('Привет', 6 * 7)"),
        (Lua, "print('Привет ' .. (6 * 7))"),
        (Js, "console.log('Привет', await Promise.resolve(6*7))"),
        (
            Ts,
            "interface A { x:number } const a:A={x:42}; console.log('Привет',a.x)",
        ),
    ] {
        let r = k.run(RunRequest::code(lang, code)).unwrap();
        assert_eq!(r.language, lang);
        assert_eq!(r.stdout, "Привет 42\n");
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}
#[test]
fn packages_and_dynamic_loading() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("pkg")).unwrap();
    fs::write(root.join("pkg/__init__.py"), "from .helper import twice").unwrap();
    fs::write(root.join("pkg/helper.py"), "def twice(x): return x*2").unwrap();
    fs::write(root.join("pkg/init.lua"), "return {n=42}").unwrap();
    fs::write(
        root.join("pkg/index.ts"),
        "export { n } from '../number.js'",
    )
    .unwrap();
    fs::write(root.join("number.ts"), "export const n:number = 42;").unwrap();
    fs::write(root.join("test.mjs"), "export const n=42;").unwrap();
    let k = at(root);
    let r = k.run_python("import pkg\nprint(pkg.twice(21))").unwrap();
    assert_eq!(r.stdout, "42\n");
    assert_eq!(r.discovered_modules.len(), 3);
    assert_eq!(k.run_lua("print(require('pkg').n)").unwrap().stdout, "42\n");
    let r = k
        .run_ts("import type { Foo } from './unused'; import {n} from './pkg'; console.log(n);")
        .unwrap();
    assert_eq!(r.stdout, "42\n");
    assert_eq!(r.discovered_modules.len(), 3);
    assert_eq!(
        k.run_js("const mod=await import('./test.mjs');console.log(mod.n)")
            .unwrap()
            .stdout,
        "42\n"
    );
}
#[test]
fn isolation_and_fresh_modules() {
    let dir = tempdir().unwrap();
    let k = at(dir.path());
    for n in [1, 2] {
        fs::write(dir.path().join("mod.js"), format!("export const n={n};")).unwrap();
        assert_eq!(
            k.run_js("import {n} from './mod.js'; console.log(n)")
                .unwrap()
                .stdout,
            format!("{n}\n")
        );
    }
    k.run_js("globalThis.secret = 1").unwrap();
    assert_eq!(
        k.run_js("console.log(typeof secret)").unwrap().stdout,
        "undefined\n"
    );
    k.run_python("import builtins;builtins.secret=1").unwrap();
    assert_eq!(
        k.run_python("print(hasattr(__builtins__, 'secret'))")
            .unwrap()
            .stdout,
        "False\n"
    );
    k.run_lua("secret=1").unwrap();
    assert_eq!(k.run_lua("print(secret)").unwrap().stdout, "nil\n");
}
#[test]
fn separate_stderr_and_host() {
    let k = Kernel::new(config()).unwrap();
    for (lang, code) in [
        (
            Python,
            "import host;host.log('I','ready');print(host.cwd())",
        ),
        (Lua, "host.log('I','ready');print(host.cwd())"),
        (Js, "host.log('I','ready');console.log(host.cwd());"),
    ] {
        let r = k.run(RunRequest::code(lang, code)).unwrap();
        assert_eq!(r.stdout, ".\n");
        assert_eq!(r.stderr.trim(), "[host:I] ready");
    }
}
#[test]
fn denied_interfaces() {
    let dir = tempdir().unwrap();
    let k = at(dir.path());
    for (lang, code) in [
        (Python, "open('test.txt','w')"),
        (Python, "import socket"),
        (Python, "import subprocess"),
        (Python, "import host;host.read_text('data')"),
        (Lua, "os.execute('')"),
        (Lua, "io.open('test.txt','w')"),
        (Lua, "load('print(1)')"),
        (Js, "import 'node:fs'"),
        (Ts, "import 'https://example.invalid/x.ts'"),
        (Js, "console.log(process.env)"),
    ] {
        assert!(
            k.run(RunRequest::code(lang, code)).is_err(),
            "{lang:?} {code}"
        );
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}
#[test]
fn paths_are_scoped() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("app");
    fs::create_dir(&root).unwrap();
    fs::write(dir.path().join("outside.js"), "export const a=1;").unwrap();
    fs::write(root.join("main.js"), "import '../outside.js';").unwrap();
    let k = at(&root);
    for p in [
        "../outside.js",
        "..\\outside.js",
        "C:\\tmp\\outside.js",
        "bad:stream.js",
        "file.py",
        "nul.js",
    ] {
        assert!(k.run(RunRequest::path(Js, p)).is_err(), "{p}");
    }
    assert!(k.run_js(dir.path().join("outside.js")).is_err());
    let mut request = RunRequest::code(Js, "console.log('hello')");
    request.working_dir = Some(dir.path().into());
    assert!(k.run(request).is_err());
    assert!(k.run_js("main.js").is_err());
    fs::hard_link(dir.path().join("outside.js"), root.join("link.js")).unwrap();
    assert!(k.run_js("link.js").is_err());
}
#[cfg(unix)]
#[test]
fn symlink_and_fifo_rejected() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().unwrap();
    let k = at(dir.path());
    fs::write(dir.path().join("a.js"), "export const a=1;").unwrap();
    symlink("a.js", dir.path().join("link.js")).unwrap();
    symlink(".", dir.path().join("folder")).unwrap();
    assert!(k.run_js("link.js").is_err());
    assert!(k.run_js("folder/a.js").is_err());
    assert!(k.run_js("import './link.js';").is_err());
    assert!(
        std::process::Command::new("mkfifo")
            .arg(dir.path().join("f.lua"))
            .status()
            .unwrap()
            .success()
    );
    assert!(k.run_lua("f.lua").is_err());
}
#[test]
fn one_language_can_be_disabled() {
    let k = Kernel::new(KernelConfig {
        python_enabled: false,
        ..config()
    })
    .unwrap();
    assert!(matches!(
        k.run_python("1"),
        Err(KernelError::Disabled("python"))
    ));
    assert_eq!(k.run_js("console.log(42)").unwrap().stdout, "42\n");
}
#[test]
fn failures_do_not_break_later_runs() {
    let k = Kernel::new(config()).unwrap();
    assert!(
        k.run_js("throw new Error('marker')")
            .unwrap_err()
            .to_string()
            .contains("marker")
    );
    assert!(k.run_ts("const x: = ;").is_err());
    assert!(k.run_lua("error('marker')").is_err());
    assert!(k.run_python("1/0").is_err());
    assert!(k.run_js_input(ScriptInput::Code("a\0b".into())).is_err());
    assert_eq!(k.run_ts("console.log(1)").unwrap().stdout, "1\n");
}
#[test]
fn bounded_input_output_and_modules() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.js"), "export const a=1;").unwrap();
    let k = Kernel::new(KernelConfig {
        base_dir: dir.path().into(),
        max_modules: 1,
        allow_inline_modules: true,
        max_source_bytes: 128,
        max_output_bytes: 64,
        ..config()
    })
    .unwrap();
    assert!(matches!(
        k.run_lua(" ".repeat(129)),
        Err(KernelError::Limit(_))
    ));
    assert!(matches!(
        k.run_js("import './a.js';"),
        Err(KernelError::Limit("modules"))
    ));
    for (lang, code) in [
        (Python, "print('x'*1000)"),
        (Lua, "print(string.rep('x',1000))"),
        (Js, "console.log('x'.repeat(1000))"),
        (Ts, "console.error('x'.repeat(1000))"),
    ] {
        assert!(
            matches!(
                k.run(RunRequest::code(lang, code)),
                Err(KernelError::Limit(_))
            ),
            "{lang:?}"
        )
    }
}
#[test]
fn deadlines_and_recovery() {
    let k = Kernel::new(KernelConfig {
        timeout: Duration::from_millis(450),
        ..config()
    })
    .unwrap();
    for (lang, code) in [
        (Python, "while True: pass"),
        (Lua, "while true do end"),
        (Js, "for(;;){}"),
        (Ts, "while(true){}"),
    ] {
        let start = Instant::now();
        assert!(
            matches!(
                k.run(RunRequest::code(lang, code)),
                Err(KernelError::Timeout)
            ),
            "{lang:?}"
        );
        assert!(start.elapsed() < Duration::from_secs(8));
    }
    assert_eq!(k.run_lua("print(42)").unwrap().stdout, "42\n");
}
#[test]
fn memory_limits_and_recovery() {
    let k = Kernel::new(KernelConfig {
        memory_bytes: 128 << 20,
        ..config()
    })
    .unwrap();
    for (lang, code) in [
        (Python, "v=bytearray(300*1024*1024)"),
        (Lua, "local s=string.rep('x',200000000)"),
        (Js, "new ArrayBuffer(300000000)"),
    ] {
        assert!(k.run(RunRequest::code(lang, code)).is_err(), "{lang:?}");
    }
    assert!(k.run_python("print(42)").is_ok());
}
#[test]
fn parallel_requests() {
    let k = Kernel::new(KernelConfig {
        max_parallel: 4,
        ..config()
    })
    .unwrap();
    std::thread::scope(|s| {
        for n in 0..4 {
            let k = &k;
            s.spawn(move || {
                assert_eq!(
                    k.run_js(format!("console.log({n})")).unwrap().stdout,
                    format!("{n}\n")
                )
            });
        }
    })
}
#[test]
fn inline_imports_are_opt_in() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("data.js"), "export const n=1;").unwrap();
    let closed = Kernel::new(KernelConfig {
        base_dir: dir.path().into(),
        ..config()
    })
    .unwrap();
    let code = "import {n} from './data.js';console.log(n);";
    assert!(closed.run_js(code).is_err());
    assert_eq!(at(dir.path()).run_js(code).unwrap().stdout, "1\n");
}
#[test]
fn promise_errors_are_observable() {
    let k = Kernel::new(config()).unwrap();
    assert!(k.run_js("Promise.reject(new Error('oops'))").is_err());
    let r = k
        .run_js("Promise.reject(1).catch(function () {console.log('fixed')});")
        .unwrap();
    assert_eq!(r.stdout, "fixed\n");
}
#[test]
fn invalid_limits_rejected() {
    for cfg in [
        KernelConfig {
            max_parallel: 0,
            ..config()
        },
        KernelConfig {
            timeout: Duration::ZERO,
            ..config()
        },
        KernelConfig {
            max_output_bytes: usize::MAX,
            ..config()
        },
    ] {
        assert!(matches!(
            Kernel::new(cfg),
            Err(KernelError::InvalidInput(_))
        ));
    }
}
#[test]
fn startup_fails_closed() {
    let dir = tempdir().unwrap();
    let missing = dir.path().join("missing");
    let k = Kernel::new(KernelConfig {
        worker_executable: Some(missing.clone()),
        python_executable: Some(missing),
        ..config()
    })
    .unwrap();
    assert!(matches!(k.run_js("1"), Err(KernelError::Sandbox(_))));
    assert!(matches!(k.run_python("1"), Err(KernelError::Sandbox(_))));
}

#[test]
fn cli_detects_files_and_reports_failures() {
    let exe = env!("CARGO_BIN_EXE_kernel-core-demo");
    let r = std::process::Command::new(exe)
        .args(["run", "examples/ts_app/main.ts"])
        .output()
        .unwrap();
    assert!(r.status.success(), "{:?}", r.stderr);
    assert!(r.stdout.ends_with(b"Delivered: 23 | spare: 1 torch\n"));
    let r = std::process::Command::new(exe)
        .args(["eval", "js", "throw new Error('marker')"])
        .output()
        .unwrap();
    assert!(!r.status.success());
    assert!(String::from_utf8_lossy(&r.stderr).contains("marker"));
}
#[test]
fn scoped_working_dir_and_paths_with_spaces() {
    let dir = tempdir().unwrap();
    let folder = dir.path().join("my app");
    fs::create_dir(&folder).unwrap();
    fs::write(
        folder.join("entry file.ts"),
        "import {n} from './n.ts';console.log(n)",
    )
    .unwrap();
    fs::write(folder.join("n.ts"), "export const n:number = 42;").unwrap();
    let mut request = RunRequest::path(Ts, "entry file.ts");
    request.working_dir = Some("my app".into());
    let report = at(dir.path()).run(request).unwrap();
    assert_eq!(report.stdout, "42\n");
    assert_eq!(report.discovered_modules, ["entry file.ts", "n.ts"]);
}
#[test]
fn combined_source_budget() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("first.js"), "import './b.js';").unwrap();
    fs::write(dir.path().join("b.js"), "console.log(123);").unwrap();
    let k = Kernel::new(KernelConfig {
        base_dir: dir.path().into(),
        max_source_bytes: 24,
        ..config()
    })
    .unwrap();
    assert!(matches!(
        k.run_js("first.js"),
        Err(KernelError::Limit("source bytes"))
    ));
}

#[test]
fn demo_runs_every_language_when_python_is_missing() {
    let missing = tempdir().unwrap();
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_kernel-core-demo"))
        .env("MLC_PYTHON", missing.path().join("not-installed.exe"))
        .arg("demo")
        .output()
        .unwrap();
    assert!(!result.status.success());
    let stdout = String::from_utf8_lossy(&result.stdout);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("Failed demos: python"), "{stderr}");
    for line in ["[js]", "[ts]", "[lua]", "Shortest path: 25 moves"] {
        assert!(stdout.contains(line), "{line} missing: {stdout} {stderr}");
    }
}

#[test]
fn default_demo_has_timing_and_modules() {
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_kernel-core-demo"))
        .env_remove("MLC_PYTHON")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert_eq!(stdout.matches(" ms | ").count(), 4);
    for modules in [
        "helpers.py, main.py",
        "cluster.js, main.js",
        "helpers.ts, main.ts",
        "main.lua, tools.lua",
    ] {
        assert!(stdout.contains(modules), "{stdout}");
    }
}

#[cfg(windows)]
#[test]
fn windows_worker_rejects_direct_unconfined_launch() {
    let r = std::process::Command::new(env!("CARGO_BIN_EXE_kernel-core-demo"))
        .arg("--mlc-worker")
        .output()
        .unwrap();
    assert!(!r.status.success());
    assert!(String::from_utf8_lossy(&r.stderr).contains("AppContainer required"));
}

#[cfg(windows)]
#[test]
fn windows_keeps_the_create_process_error_code() {
    let dir = tempdir().unwrap();
    let invalid = dir.path().join("broken worker.exe");
    fs::write(&invalid, b"invalid PE file").unwrap();
    let k = Kernel::new(KernelConfig {
        worker_executable: Some(invalid),
        ..config()
    })
    .unwrap();
    let error = k.run_js("console.log(42)").unwrap_err().to_string();
    assert!(
        error.contains("CreateProcessW(AppContainer) [Win32 193]"),
        "{error}"
    );
}

#[cfg(windows)]
#[test]
fn appcontainer_launch_recovers_missing_localappdata() {
    // Run in a separate process to avoid mutating the test runner's environment.
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_kernel-core-demo"))
        .env_remove("LOCALAPPDATA")
        .args(["eval", "js", "console.log(42)"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(result.stdout, b"42\n");
}
