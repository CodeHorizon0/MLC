//! Per-run AppContainer, read-only runtime and one-process job.
mod environment;
mod isolation;
mod launch;
use crate::{
    KernelConfig, KernelError as E, KernelResult as Result, error::sandbox, protocol::Header,
};
use isolation::Profile;
use std::{
    fs::{self, File},
    io,
    os::windows::io::{AsRawHandle, OwnedHandle},
    path::Path,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::*,
};

pub struct Child {
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<File>,
    process: OwnedHandle,
    _job: OwnedHandle,
    _stage: tempfile::TempDir,
    _profile: Profile,
}

fn winerr(stage: &str) -> E {
    let e = io::Error::last_os_error();
    sandbox(format!(
        "{stage} [Win32 {}]: {e}",
        e.raw_os_error().unwrap_or_default()
    ))
}
fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.as_ref().encode_wide().chain([0]).collect()
}
pub fn verify_worker() -> Result<()> {
    // SAFETY: pseudo-handle stays valid for the calling process.
    isolation::verify(unsafe { GetCurrentProcess() }, None)
}
fn copy(src: &Path, dst: &Path) -> io::Result<()> {
    let mut output = File::create_new(dst)?;
    io::copy(&mut File::open(src)?, &mut output)?;
    Ok(())
}
fn copy_group(src: &Path, dst: &Path, accept: impl Fn(&str) -> bool) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for item in fs::read_dir(src)? {
        let item = item?;
        let name = item.file_name();
        if item.file_type()?.is_file() && accept(&name.to_string_lossy().to_ascii_lowercase()) {
            copy(&item.path(), &dst.join(name))?;
        }
    }
    Ok(())
}
pub fn is_python_home(dir: &Path) -> bool {
    dir.join("python3.dll").is_file() || dir.join("Lib/encodings/__init__.py").is_file()
}
fn python_files(exe: &Path, stage: &Path) -> Result<()> {
    let home = exe
        .parent()
        .ok_or_else(|| sandbox("invalid CPython location"))?;
    copy_group(home, stage, |s| {
        s.starts_with("python3") && (s.ends_with(".dll") || s.ends_with(".zip"))
            || s.starts_with("vcruntime") && s.ends_with(".dll")
    })?;
    if home.join("DLLs").is_dir() {
        copy_group(&home.join("DLLs"), &stage.join("DLLs"), |s| {
            matches!(s, "_json.pyd" | "math.pyd" | "_struct.pyd")
        })?;
    }
    if home.join("Lib").is_dir() {
        for sub in [
            "Lib",
            "Lib/encodings",
            "Lib/importlib",
            "Lib/collections",
            "Lib/re",
            "Lib/json",
        ] {
            let src = home.join(sub);
            if src.is_dir() {
                copy_group(&src, &stage.join(sub), |s| s.ends_with(".py"))?;
            }
        }
    }
    Ok(())
}

pub fn spawn(path: &Path, python: bool, cfg: &KernelConfig, _: &mut Header) -> Result<Child> {
    let block = environment::for_appcontainer()?;
    let stage = tempfile::Builder::new()
        .prefix("mlc-")
        .rand_bytes(24)
        .tempdir()?;
    let dir = stage.path();
    let name = dir
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or_else(|| sandbox("invalid staging name"))?;
    let profile = Profile::create(name)?;
    let permissions = profile.permissions(dir)?;
    let exe = dir.join(if python { "python.exe" } else { "mlc.exe" });
    copy(path, &exe)?;
    let args = if python {
        python_files(path, dir)?;
        format!("-I -S -B -X utf8 -c \"{}\"", crate::kernel::bootstrap())
    } else {
        "--mlc-worker".into()
    };
    let worker = launch::start(&exe, &args, &block, &profile, permissions, cfg.memory_bytes)?;
    Ok(Child {
        stdin: Some(worker.input),
        stdout: Some(worker.output),
        stderr: Some(worker.errors),
        process: worker.process,
        _job: worker.job,
        _stage: stage,
        _profile: profile,
    })
}

pub fn wait(child: Child, timeout: Duration) -> Result<(bool, String)> {
    let process = child.process.as_raw_handle();
    // SAFETY: the job and process are owned until after waiting and reading the status.
    unsafe {
        match WaitForSingleObject(process, timeout.as_millis() as u32) {
            WAIT_OBJECT_0 => {
                let mut status = 0;
                if GetExitCodeProcess(process, &mut status) == 0 {
                    return Err(winerr("GetExitCodeProcess"));
                }
                Ok((status == 0, format!("exit 0x{status:08X}")))
            }
            WAIT_TIMEOUT => {
                if TerminateProcess(process, 1) != 0 {
                    WaitForSingleObject(process, 5000);
                }
                Err(E::Timeout)
            }
            _ => Err(winerr("WaitForSingleObject")),
        }
    }
}
