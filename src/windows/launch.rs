use super::{
    Result,
    isolation::{self, Descriptor, Profile},
    sandbox, wide, winerr,
};
use std::{
    fs::File,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation},
    Security::{SECURITY_ATTRIBUTES, SECURITY_CAPABILITIES},
    System::{JobObjects::*, Pipes::CreatePipe, Threading::*},
};

pub(super) struct Worker {
    pub process: OwnedHandle,
    pub job: OwnedHandle,
    pub input: File,
    pub output: File,
    pub errors: File,
}

fn pipe(sd: &Descriptor, child_reads: bool) -> Result<(File, OwnedHandle)> {
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 1,
    };
    let (mut read, mut write) = (null_mut(), null_mut());
    // SAFETY: CreatePipe returns distinct owned handles. Only the child endpoint may be inherited.
    unsafe {
        if CreatePipe(&mut read, &mut write, &sa, 0) == 0 {
            return Err(winerr("CreatePipe"));
        }
        let (parent, child) = if child_reads {
            (write, read)
        } else {
            (read, write)
        };
        let parent = File::from_raw_handle(parent);
        let child = OwnedHandle::from_raw_handle(child);
        if SetHandleInformation(parent.as_raw_handle(), HANDLE_FLAG_INHERIT, 0) == 0 {
            return Err(winerr("SetHandleInformation"));
        }
        Ok((parent, child))
    }
}
fn job(memory: usize) -> Result<OwnedHandle> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_PROCESS_MEMORY
        | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    limits.ProcessMemoryLimit = memory;
    // SAFETY: the job is unnamed, non-inheritable and held for the lifetime of the worker.
    unsafe {
        let raw = CreateJobObjectW(null(), null());
        if raw.is_null() {
            return Err(winerr("CreateJobObjectW"));
        }
        let job = OwnedHandle::from_raw_handle(raw);
        if SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ) == 0
        {
            return Err(winerr("SetInformationJobObject"));
        }
        Ok(job)
    }
}

struct Attributes<'a> {
    storage: Vec<usize>,
    _caps: &'a SECURITY_CAPABILITIES,
    _handles: &'a [HANDLE; 3],
}
impl<'a> Attributes<'a> {
    fn new(caps: &'a SECURITY_CAPABILITIES, handles: &'a [HANDLE; 3]) -> Result<Self> {
        let mut bytes = 0;
        // SAFETY: query required bytes first. The list and both attribute values outlive CreateProcessW.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut bytes);
            if bytes == 0 {
                return Err(winerr("InitializeProcThreadAttributeList(size)"));
            }
            let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
            let list = storage.as_mut_ptr().cast();
            if InitializeProcThreadAttributeList(list, 2, 0, &mut bytes) == 0 {
                return Err(winerr("InitializeProcThreadAttributeList"));
            }
            let owned = Self {
                storage,
                _caps: caps,
                _handles: handles,
            };
            if UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
                std::ptr::from_ref(caps).cast(),
                size_of_val(caps),
                null_mut(),
                null(),
            ) == 0
            {
                return Err(winerr("UpdateProcThreadAttribute(capabilities)"));
            }
            if UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast(),
                size_of_val(handles),
                null_mut(),
                null(),
            ) == 0
            {
                return Err(winerr("UpdateProcThreadAttribute(handles)"));
            }
            Ok(owned)
        }
    }
}
impl Drop for Attributes<'_> {
    fn drop(&mut self) {
        // SAFETY: initialized lists are deleted before their storage is released.
        unsafe { DeleteProcThreadAttributeList(self.storage.as_mut_ptr().cast()) }
    }
}
pub(super) fn start(
    exe: &Path,
    args: &str,
    env: &[u16],
    profile: &Profile,
    permissions: Descriptor,
    memory: usize,
) -> Result<Worker> {
    let job = job(memory)?;
    let (input, stdin) = pipe(&permissions, true)?;
    let (output, stdout) = pipe(&permissions, false)?;
    let (errors, stderr) = pipe(&permissions, false)?;
    let handles = [
        stdin.as_raw_handle(),
        stdout.as_raw_handle(),
        stderr.as_raw_handle(),
    ];
    let caps = profile.capabilities();
    let mut attributes = Attributes::new(&caps, &handles)?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = handles[0];
    startup.StartupInfo.hStdOutput = handles[1];
    startup.StartupInfo.hStdError = handles[2];
    startup.lpAttributeList = attributes.storage.as_mut_ptr().cast();
    let mut info = PROCESS_INFORMATION::default();
    let mut cmd = std::ffi::OsString::from("\"");
    cmd.push(exe);
    cmd.push("\" ");
    cmd.push(args);
    let mut cmd = wide(cmd);
    let cwd = wide(
        exe.parent()
            .ok_or_else(|| sandbox("missing runtime directory"))?,
    );
    let application = wide(exe);
    let flags = EXTENDED_STARTUPINFO_PRESENT
        | CREATE_SUSPENDED
        | CREATE_NO_WINDOW
        | CREATE_UNICODE_ENVIRONMENT;
    if !env.ends_with(&[0, 0]) {
        return Err(sandbox("invalid environment block"));
    }
    // SAFETY: all pointers remain valid, the command line is writable and the handle list is explicit.
    unsafe {
        if CreateProcessW(
            application.as_ptr(),
            cmd.as_mut_ptr(),
            null(),
            null(),
            1,
            flags,
            env.as_ptr().cast(),
            cwd.as_ptr(),
            (&raw const startup).cast(),
            &mut info,
        ) == 0
        {
            // Capture the error before dropping the pipes or attribute list.
            return Err(winerr("CreateProcessW(AppContainer)"));
        }
        let process = OwnedHandle::from_raw_handle(info.hProcess);
        let thread = OwnedHandle::from_raw_handle(info.hThread);
        let activate = || -> Result<()> {
            if AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) == 0 {
                return Err(winerr("AssignProcessToJobObject"));
            }
            isolation::verify(process.as_raw_handle(), Some(profile))?;
            if ResumeThread(thread.as_raw_handle()) == u32::MAX {
                return Err(winerr("ResumeThread"));
            }
            Ok(())
        };
        if let Err(e) = activate() {
            TerminateProcess(process.as_raw_handle(), 1);
            WaitForSingleObject(process.as_raw_handle(), 5000);
            return Err(e);
        }
        Ok(Worker {
            process,
            job,
            input,
            output,
            errors,
        })
    }
}
