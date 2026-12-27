#![deny(unsafe_op_in_unsafe_fn)]
//! Process-isolated Python, JavaScript, TypeScript and Lua execution.
pub mod config;
pub mod error;
mod graph;
pub mod kernel;
#[cfg(target_os = "linux")]
mod linux;
mod protocol;
#[cfg(windows)]
mod windows;
#[cfg(all(test, not(windows)))]
#[path = "windows/environment.rs"]
mod windows_environment_tests;
#[cfg(not(any(windows, target_os = "linux")))]
compile_error!("MLC requires the Linux or Windows sandbox");
mod js_runtime;
mod lua_runtime;
mod worker;

pub use config::{KernelConfig, Language, RunReport, RunRequest, ScriptInput, ScriptInputSource};
pub use error::{KernelError, KernelResult};
pub use kernel::Kernel;
#[doc(hidden)]
pub use worker::worker_main;
