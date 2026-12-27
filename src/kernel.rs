#[cfg(target_os = "linux")]
use crate::linux as platform;
#[cfg(windows)]
use crate::windows as platform;
use crate::{
    KernelConfig, KernelError as E, KernelResult as Result, Language, RunReport, RunRequest,
    ScriptInput, ScriptInputSource,
    error::sandbox,
    graph::Sources,
    protocol::{Header, exchange},
};
use cap_std::{ambient_authority, fs::Dir};
use std::{
    env,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

pub struct Kernel {
    config: KernelConfig,
    root: Dir,
    active: AtomicUsize,
}
struct Slot<'a>(&'a AtomicUsize);
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}
pub(crate) fn bootstrap() -> String {
    format!(
        "import sys;exec(sys.stdin.buffer.read({}))",
        include_bytes!("python.py").len()
    )
}

fn trusted(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() || !path.is_file() {
        return Err(sandbox("expected an absolute executable path"));
    }
    Ok(path.canonicalize()?)
}
fn executable(cfg: &KernelConfig, python: bool) -> Result<PathBuf> {
    if python {
        if let Some(path) = &cfg.python_executable {
            return trusted(path);
        }
        let names = if cfg!(windows) {
            ["python.exe", "python3.exe"]
        } else {
            ["python3", "python"]
        };
        let path = env::var_os("PATH").unwrap_or_default();
        for dir in env::split_paths(&path).filter(|p| p.is_absolute()) {
            for name in names {
                let p = dir.join(name);
                if !p.is_file() {
                    continue;
                }
                #[cfg(windows)]
                if !crate::windows::is_python_home(&dir) {
                    continue;
                }
                return trusted(&p);
            }
        }
        return Err(sandbox("CPython not found, configure python_executable"));
    }
    if let Some(path) = &cfg.worker_executable {
        return trusted(path);
    }
    let current = env::current_exe()?;
    let mut folder = current
        .parent()
        .ok_or_else(|| sandbox("no binary folder"))?;
    if folder.ends_with("deps") || folder.ends_with("examples") {
        folder = folder
            .parent()
            .ok_or_else(|| sandbox("missing target directory"))?;
    }
    let path = folder.join(format!("kernel-core-demo{}", env::consts::EXE_SUFFIX));
    if !path.is_file() {
        return Err(sandbox("build kernel-core-demo or set worker_executable"));
    }
    trusted(&path)
}
macro_rules! runners {
    ($name:ident,$method:ident,$lang:ident) => {
        pub fn $name(&self, input: impl ScriptInputSource) -> Result<RunReport> {
            self.$method(input.into_script_input(&self.config.base_dir))
        }
        pub fn $method(&self, input: ScriptInput) -> Result<RunReport> {
            self.run(RunRequest {
                language: Language::$lang,
                input,
                working_dir: None,
            })
        }
    };
}
impl Kernel {
    pub fn new(mut config: KernelConfig) -> Result<Self> {
        if !(1..=64).contains(&config.max_parallel)
            || !(1..=4096).contains(&config.max_modules)
            || !(1..=64 << 20).contains(&config.max_source_bytes)
            || !(1..=16 << 20).contains(&config.max_output_bytes)
            || !(64 << 20..=8usize << 30).contains(&config.memory_bytes)
            || !(Duration::from_millis(1)..=Duration::from_secs(300)).contains(&config.timeout)
        {
            return Err(E::InvalidInput("out-of-range limits".into()));
        }
        config.base_dir = config.base_dir.canonicalize()?;
        let root = Dir::open_ambient_dir(&config.base_dir, ambient_authority())?;
        Ok(Self {
            config,
            root,
            active: AtomicUsize::new(0),
        })
    }
    pub fn config(&self) -> &KernelConfig {
        &self.config
    }
    runners!(run_python, run_python_input, Python);
    runners!(run_js, run_js_input, Js);
    runners!(run_ts, run_ts_input, Ts);
    runners!(run_lua, run_lua_input, Lua);

    pub fn run(&self, request: RunRequest) -> Result<RunReport> {
        let cfg = &self.config;
        let start = Instant::now();
        let language = request.language;
        let enabled = match language {
            Language::Python => cfg.python_enabled,
            Language::Lua => cfg.lua_enabled,
            Language::Js => cfg.js_enabled,
            Language::Ts => cfg.ts_enabled,
        };
        if !enabled {
            return Err(E::Disabled(language.as_str()));
        }
        self.active
            .try_update(Ordering::Acquire, Ordering::Relaxed, |n| {
                (n < cfg.max_parallel).then_some(n + 1)
            })
            .map_err(|_| E::Busy)?;
        let _slot = Slot(&self.active);
        let mut sources = Sources::new(&self.root, cfg, request)?;
        let python = language == Language::Python;
        let path = executable(cfg, python)?;
        let mut header = Header {
            language,
            entry: sources.entry.clone(),
            memory: cfg.memory_bytes,
            filter: vec![],
        };
        let mut child = platform::spawn(&path, python, cfg, &mut header)?;
        let input = child.stdin.take().expect("piped stdin");
        let output = child.stdout.take().expect("piped stdout");
        let errors = child.stderr.take().expect("piped stderr");
        let max = cfg.max_output_bytes;
        let (status, out, err) = std::thread::scope(|s| {
            let tx = std::thread::Builder::new()
                .spawn_scoped(s, || exchange(input, output, header, &mut sources, max));
            let rx = std::thread::Builder::new().spawn_scoped(s, move || {
                let mut buf = Vec::new();
                errors.take(max as u64 + 1).read_to_end(&mut buf)?;
                if buf.len() > max {
                    return Err(E::Limit("stderr"));
                }
                Ok(buf)
            });
            let status = platform::wait(child, cfg.timeout);
            let out = tx?.join().map_err(|_| E::Protocol)?;
            let err = rx?.join().map_err(|_| E::Protocol)?;
            Ok::<_, E>((status, out, err))
        })?;
        let stderr = String::from_utf8_lossy(&err?).into_owned();
        let out = match out {
            Err(e) if !matches!(e, E::Io(_)) => return Err(e),
            result => result,
        };
        let (success, code) = status?;
        if !success {
            return Err(E::Runtime(language.as_str(), code, stderr));
        }
        let stdout = String::from_utf8(out?).map_err(|_| E::Protocol)?;
        Ok(RunReport {
            language,
            entry_path: sources.path.clone(),
            discovered_modules: sources.names(),
            stdout,
            stderr,
            elapsed: start.elapsed(),
        })
    }
}
