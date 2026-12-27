use crate::{
    Language,
    protocol::{Header, receive},
};
use std::io;
pub fn worker_main() -> Result<(), String> {
    #[cfg(windows)]
    crate::windows::verify_worker().map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    crate::linux::restrict().map_err(|e| e.to_string())?;
    let read = || {
        receive(&mut io::stdin().lock())
            .map_err(|e| e.to_string())?
            .ok_or_else(|| String::from("missing frame"))
    };
    let header: Header = serde_json::from_slice(&read()?).map_err(|e| e.to_string())?;
    let source = String::from_utf8(read()?).map_err(|e| e.to_string())?;
    match header.language {
        Language::Js | Language::Ts => crate::js_runtime::execute(header, source),
        Language::Lua => crate::lua_runtime::execute(header, source),
        Language::Python => Err("invalid worker language".into()),
    }
}
