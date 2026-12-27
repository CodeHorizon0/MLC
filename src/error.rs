use thiserror::Error;

#[derive(Debug, Error)]
pub enum KernelError {
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid request: {0}")]
    InvalidInput(String),
    #[error("disabled language: {0}")]
    Disabled(&'static str),
    #[error("access denied: {0}")]
    Denied(String),
    #[error("all execution slots are busy")]
    Busy,
    #[error("limit exceeded: {0}")]
    Limit(&'static str),
    #[error("execution timed out")]
    Timeout,
    #[error("sandbox initialization failed: {0}")]
    Sandbox(String),
    #[error("{0} execution failed ({1}): {2}")]
    Runtime(&'static str, String, String),
    #[error("invalid worker message")]
    Protocol,
}
pub type KernelResult<T> = Result<T, KernelError>;
pub(crate) fn sandbox(e: impl std::fmt::Display) -> KernelError {
    KernelError::Sandbox(e.to_string())
}
