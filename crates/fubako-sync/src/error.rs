use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Error {
    #[error("Syncthing does not answer: {0}")]
    Unreachable(String),
    #[error("Syncthing refused the API key")]
    Unauthorized,
    #[error("Syncthing answered {status}: {reason}")]
    Status { status: u16, reason: String },
    #[error("Syncthing's answer makes no sense: {0}")]
    Protocol(String),
    #[error("Syncthing has no API key")]
    NoKey,
    /// It is there, but cannot be asked.
    #[error("{0}")]
    Closed(String),
}
