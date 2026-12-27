//! Minimal UTF-16 environment for CreateProcessW with SECURITY_CAPABILITIES.
use crate::{KernelResult, error::sandbox};

#[cfg(windows)]
pub(super) fn for_appcontainer() -> KernelResult<Vec<u16>> {
    use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_Windows};
    let local = directory("LOCALAPPDATA", &FOLDERID_LocalAppData)?;
    let system = directory("SystemRoot", &FOLDERID_Windows)?;
    encode(&local, &system)
}

#[cfg(windows)]
fn directory(name: &str, id: &windows_sys::core::GUID) -> KernelResult<Vec<u16>> {
    use std::{
        ffi::OsString,
        os::windows::ffi::{OsStrExt, OsStringExt},
        path::Path,
        ptr::null_mut,
    };
    use windows_sys::Win32::{System::Com::CoTaskMemFree, UI::Shell::SHGetKnownFolderPath};

    if let Some(value) = std::env::var_os(name).filter(|v| Path::new(v).is_absolute()) {
        return Ok(value.encode_wide().collect());
    }

    let mut path = null_mut();
    // SAFETY: the OS allocates a terminated path for the current user, freed after copying.
    let hr = unsafe { SHGetKnownFolderPath(id, 0, null_mut(), &mut path) };
    if hr < 0 || path.is_null() {
        // SAFETY: the API requires freeing any returned buffer even on failure.
        unsafe { CoTaskMemFree(path.cast()) };
        return Err(sandbox(format!(
            "missing {name}, SHGetKnownFolderPath [HRESULT 0x{hr:08X}]"
        )));
    }
    let value = unsafe {
        let mut len = 0;
        while *path.add(len) != 0 {
            len += 1;
        }
        let value = std::slice::from_raw_parts(path, len).to_vec();
        CoTaskMemFree(path.cast());
        value
    };
    if !Path::new(&OsString::from_wide(&value)).is_absolute() {
        return Err(sandbox(format!("no absolute directory for {name}")));
    }
    Ok(value)
}

fn encode(local: &[u16], system: &[u16]) -> KernelResult<Vec<u16>> {
    // AppContainer needs LOCALAPPDATA even when the executable path is absolute.
    // Keep entries sorted and never copy the full environment into the worker.
    let mut block = Vec::with_capacity(local.len() + system.len() + 28);
    for (name, value) in [("LOCALAPPDATA", local), ("SystemRoot", system)] {
        if value.is_empty() || value.contains(&0) {
            return Err(sandbox(format!("invalid {name} for AppContainer")));
        }
        block.extend(name.encode_utf16());
        block.push(b'=' as u16);
        block.extend_from_slice(value);
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_appcontainer_block_preserves_non_ascii_paths() {
        let local = r"D:\Users\Тест 🚀\AppData\Local"
            .encode_utf16()
            .collect::<Vec<_>>();
        let system = r"C:\Windows".encode_utf16().collect::<Vec<_>>();
        let expected =
            "LOCALAPPDATA=D:\\Users\\Тест 🚀\\AppData\\Local\0SystemRoot=C:\\Windows\0\0";
        assert_eq!(
            encode(&local, &system).unwrap(),
            expected.encode_utf16().collect::<Vec<_>>()
        );
    }
    #[test]
    fn rejects_missing_or_injected_variables() {
        let valid = r"C:\Windows".encode_utf16().collect::<Vec<_>>();
        let injected = "a\0OTHER=value".encode_utf16().collect::<Vec<_>>();
        for bad in [&[][..], injected.as_slice()] {
            assert!(
                encode(bad, &valid)
                    .unwrap_err()
                    .to_string()
                    .contains("LOCALAPPDATA")
            );
            assert!(
                encode(&valid, bad)
                    .unwrap_err()
                    .to_string()
                    .contains("SystemRoot")
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn native_environment_is_limited_to_two_paths() {
        let block = for_appcontainer().unwrap();
        let fields = block.split(|&v| v == 0).collect::<Vec<_>>();
        assert_eq!(fields.len(), 4);
        for (field, key) in fields.iter().zip(["LOCALAPPDATA=", "SystemRoot="]) {
            assert!(field.starts_with(&key.encode_utf16().collect::<Vec<_>>()));
            assert!(field.len() > key.len());
        }
        assert!(fields[2].is_empty() && fields[3].is_empty());
    }
}
