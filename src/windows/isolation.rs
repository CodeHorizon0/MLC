use super::{Result, sandbox, wide, winerr};
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, LocalFree},
    Security::{Authorization::*, Isolation::*, *},
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

pub(super) struct Profile {
    name: Vec<u16>,
    pub sid: PSID,
}
impl Drop for Profile {
    fn drop(&mut self) {
        // SAFETY: only profiles created here are deleted. The returned SID requires FreeSid.
        unsafe {
            FreeSid(self.sid);
            DeleteAppContainerProfile(self.name.as_ptr());
        }
    }
}
impl Profile {
    pub fn create(name: &str) -> Result<Self> {
        let name = wide(name);
        let mut sid = null_mut();
        // SAFETY: arguments are terminated and no capabilities are passed.
        let hr = unsafe {
            CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                null(),
                0,
                &mut sid,
            )
        };
        if hr < 0 {
            return Err(sandbox(format!(
                "CreateAppContainerProfile [HRESULT 0x{hr:08X}]"
            )));
        }
        Ok(Self { name, sid })
    }
    pub fn permissions(&self, dir: &Path) -> Result<Descriptor> {
        // SAFETY: SID storage is retained until conversion to text completes.
        let user = unsafe {
            let mut data = [0usize; 32];
            token_data(GetCurrentProcess(), TokenUser, &mut data)?;
            sid_text((*data.as_ptr().cast::<TOKEN_USER>()).User.Sid)?
        };
        let package = sid_text(self.sid)?;
        let acl = Descriptor::new(&format!(
            "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{user})(A;OICI;FRFX;;;{package})"
        ))?;
        let mut dacl = null_mut();
        let mut present = 0;
        let mut defaulted = 0;
        // SAFETY: dacl borrows acl. Both remain live until the call completes.
        if unsafe { GetSecurityDescriptorDacl(acl.0, &mut present, &mut dacl, &mut defaulted) } == 0
        {
            return Err(winerr("GetSecurityDescriptorDacl"));
        }
        if present == 0 || dacl.is_null() {
            return Err(sandbox("missing runtime DACL"));
        }
        // SAFETY: apply only the DACL to the newly allocated, empty runtime directory.
        let status = unsafe {
            SetNamedSecurityInfoW(
                wide(dir).as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                dacl,
                null(),
            )
        };
        if status != 0 {
            let error = std::io::Error::from_raw_os_error(status as i32);
            return Err(sandbox(format!(
                "SetNamedSecurityInfoW(runtime) [Win32 {status}]: {error}"
            )));
        }
        // Only this worker and its supervisor need to access these anonymous pipes.
        Descriptor::new(&format!(
            "D:P(A;;GA;;;SY)(A;;GA;;;{user})(A;;GRGW;;;{package})S:(ML;;NW;;;LW)"
        ))
    }
    pub fn capabilities(&self) -> SECURITY_CAPABILITIES {
        SECURITY_CAPABILITIES {
            AppContainerSid: self.sid,
            ..Default::default()
        }
    }
}
pub(super) struct Descriptor(pub PSECURITY_DESCRIPTOR);
impl Descriptor {
    fn new(sddl: &str) -> Result<Self> {
        let mut sd = null_mut();
        // SAFETY: the OS allocates a self-relative security descriptor owned by this guard.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide(sddl).as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            )
        } == 0
        {
            return Err(winerr(
                "ConvertStringSecurityDescriptorToSecurityDescriptorW",
            ));
        }
        Ok(Self(sd))
    }
}
impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: one LocalFree per successful conversion.
        unsafe {
            LocalFree(self.0);
        }
    }
}
fn sid_text(sid: PSID) -> Result<String> {
    let mut text = null_mut();
    // SAFETY: the input is a live SID returned by Windows. The OS returns a terminated string.
    unsafe {
        if ConvertSidToStringSidW(sid, &mut text) == 0 {
            return Err(winerr("ConvertSidToStringSidW"));
        }
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1
        }
        let value = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Ok(value)
    }
}
fn token_data(process: HANDLE, kind: TOKEN_INFORMATION_CLASS, buf: &mut [usize]) -> Result<()> {
    let mut raw = null_mut();
    let mut size = 0;
    // SAFETY: output buffer is pointer-aligned. The OS checks its size for the requested class.
    unsafe {
        if OpenProcessToken(process, TOKEN_QUERY, &mut raw) == 0 {
            return Err(winerr("OpenProcessToken"));
        }
        let token = OwnedHandle::from_raw_handle(raw);
        if GetTokenInformation(
            token.as_raw_handle(),
            kind,
            buf.as_mut_ptr().cast(),
            size_of_val(buf) as u32,
            &mut size,
        ) == 0
        {
            return Err(winerr("GetTokenInformation"));
        }
    }
    Ok(())
}
pub(super) fn verify(process: HANDLE, expected: Option<&Profile>) -> Result<()> {
    let mut data = [0usize; 32];
    token_data(process, TokenIsAppContainer, &mut data)?;
    if data[0] == 0 {
        return Err(sandbox("AppContainer required"));
    }
    if let Some(profile) = expected {
        token_data(process, TokenAppContainerSid, &mut data)?;
        // SAFETY: GetTokenInformation populated the header and SID in this aligned buffer.
        let sid =
            unsafe { (*data.as_ptr().cast::<TOKEN_APPCONTAINER_INFORMATION>()).TokenAppContainer };
        if sid.is_null() || unsafe { EqualSid(sid, profile.sid) } == 0 {
            return Err(sandbox("unexpected AppContainer SID"));
        }
    }
    Ok(())
}
