//! Stable index diagnostics. Messages are display-only, including old agent replies.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    AgentUnavailable,
    AgentNotInstalled,
    DatabaseMissing,
    DatabaseInvalid,
    CompileEntryMissing,
    #[default]
    #[serde(other)]
    Other,
}

#[derive(Debug)]
pub struct IndexError {
    pub code: ErrorCode,
    pub message: String,
}

impl IndexError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl From<String> for IndexError {
    fn from(message: String) -> Self {
        Self::new(ErrorCode::Other, message)
    }
}
impl From<&str> for IndexError {
    fn from(message: &str) -> Self {
        Self::new(ErrorCode::Other, message)
    }
}

impl std::fmt::Display for IndexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for IndexError {}
