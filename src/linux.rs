use crate::{
    KernelConfig, KernelError as E, KernelResult as Result, error::sandbox, protocol::Header,
};
use seccompiler::{BpfProgram, SeccompAction, SeccompFilter};
use std::{
    io,
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn policy() -> Result<BpfProgram> {
    use libc::*;
    let calls = [
        SYS_read,
        SYS_write,
        SYS_writev,
        SYS_close,
        SYS_exit,
        SYS_exit_group,
        SYS_brk,
        SYS_munmap,
        SYS_mremap,
        SYS_madvise,
        SYS_futex,
        SYS_clock_gettime,
        SYS_gettimeofday,
        SYS_clock_nanosleep,
        SYS_nanosleep,
        SYS_getpid,
        SYS_gettid,
        SYS_getrandom,
        SYS_sched_yield,
        SYS_rt_sigaction,
        SYS_rt_sigprocmask,
        SYS_rt_sigreturn,
        SYS_sigaltstack,
        SYS_getrusage,
        SYS_times,
        SYS_restart_syscall,
    ];
    let mut rules = std::collections::BTreeMap::from_iter(calls.map(|n| (n, vec![])));
    use seccompiler::{SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompRule};
    for call in [SYS_mmap, SYS_mprotect] {
        let no_exec = SeccompCondition::new(
            2,
            SeccompCmpArgLen::Dword,
            SeccompCmpOp::MaskedEq(PROT_EXEC as u64),
            0,
        )
        .map_err(sandbox)?;
        rules.insert(
            call,
            vec![SeccompRule::new(vec![no_exec]).map_err(sandbox)?],
        );
    }
    SeccompFilter::new(
        rules,
        SeccompAction::Errno(EPERM as u32),
        SeccompAction::Allow,
        std::env::consts::ARCH.try_into().map_err(sandbox)?,
    )
    .map_err(sandbox)?
    .try_into()
    .map_err(sandbox)
}
pub(crate) fn restrict() -> Result<()> {
    seccompiler::apply_filter_all_threads(&policy()?).map_err(sandbox)
}
pub type Child = std::process::Child;
pub fn spawn(path: &Path, python: bool, cfg: &KernelConfig, head: &mut Header) -> Result<Child> {
    let mut cmd = Command::new(path);
    if python {
        head.filter = policy()?
            .iter()
            .map(|ins| (ins.code, ins.jt, ins.jf, ins.k))
            .collect();
        cmd.args([
            "-I",
            "-S",
            "-B",
            "-X",
            "utf8",
            "-c",
            &crate::kernel::bootstrap(),
        ]);
    } else {
        cmd.arg("--mlc-worker");
    }
    cmd.env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mem = cfg.memory_bytes as u64;
    let cpu = cfg.timeout.as_secs() + 2;
    // SAFETY: only async-signal-safe syscalls between fork and exec. Keep Rust's exec error pipe until exec.
    unsafe {
        cmd.pre_exec(move || {
            if libc::syscall(
                libc::SYS_close_range,
                3u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) != 0
                || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
            {
                return Err(io::Error::last_os_error());
            }
            for (resource, limit) in [
                (libc::RLIMIT_AS, mem),
                (libc::RLIMIT_CORE, 0),
                (libc::RLIMIT_FSIZE, 0),
                (libc::RLIMIT_CPU, cpu),
                (libc::RLIMIT_NOFILE, 64),
            ] {
                let r = libc::rlimit {
                    rlim_cur: limit,
                    rlim_max: limit,
                };
                if libc::setrlimit(resource, &r) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    cmd.spawn().map_err(sandbox)
}
pub fn wait(mut child: Child, timeout: Duration) -> Result<(bool, String)> {
    let start = Instant::now();
    // A pidfd avoids periodic wakeups and does not change the embedding application's signal handlers.
    // SAFETY: the PID is owned by this Child. poll receives one live descriptor.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id(), 0) as i32 };
    let result = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Ok((s.success(), s.to_string())),
            Err(e) => break Err(E::Io(e)),
            Ok(None) => (),
        }
        let Some(left) = timeout.checked_sub(start.elapsed()) else {
            break Err(E::Timeout);
        };
        if fd < 0 {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        let mut p = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: p is valid for one pollfd.
        if unsafe { libc::poll(&mut p, 1, (left.as_millis() + 1) as i32) } < 0 {
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                break Err(E::Io(e));
            }
        }
    };
    if fd >= 0 {
        // SAFETY: fd was created here and is closed exactly once.
        unsafe {
            libc::close(fd);
        }
    }
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn filter_blocks_file_and_socket_syscalls() {
        use std::{env, fs::File, net::UdpSocket, process};
        const FLAG: &str = "MLC_SECCOMP_SELFTEST";
        if env::var_os(FLAG).is_some() {
            File::open("/dev/null").unwrap();
            super::restrict().unwrap();
            let file = File::open("/dev/null").unwrap_err();
            let socket = UdpSocket::bind("127.0.0.1:0").unwrap_err();
            process::exit(
                if file.raw_os_error() == Some(libc::EPERM)
                    && socket.raw_os_error() == Some(libc::EPERM)
                {
                    0
                } else {
                    1
                },
            );
        }
        let status = process::Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "linux::tests::filter_blocks_file_and_socket_syscalls",
            ])
            .env(FLAG, "1")
            .status()
            .unwrap();
        assert!(status.success());
    }
}
