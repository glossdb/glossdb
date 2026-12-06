//! One enum of codes. The engine's own error is kept; its kind, not its wording, picks the code.

use duckdb_neo::error::DuckDBError as D;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// The engine refused a statement: the caller sends another.
    Statement,
    /// No turn, a conflict with another process, or the server stops: send it again.
    Busy,
    Deadline,
    /// The caller went. Logged, sent to nobody.
    Gone,
    Internal,
}

#[derive(Debug, thiserror::Error)]
#[error("{code:?}: {message}")]
pub struct Error {
    pub code: Code,
    pub message: String,
    /// The engine's own kind of error, where the engine refused.
    pub engine: Option<String>,
    /// Which statement of the call, from 1.
    pub statement: Option<usize>,
}

impl Error {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Error {
            code,
            message: message.into(),
            engine: None,
            statement: None,
        }
    }
}

impl From<duckdb_neo::Error> for Error {
    fn from(e: duckdb_neo::Error) -> Self {
        let code = match e.code {
            D::RuntimeInterrupt | D::DatabaseTransaction => Code::Busy,
            D::RuntimeInternal | D::RuntimeFatal | D::RuntimeNullPointer | D::Api => Code::Internal,
            _ => Code::Statement,
        };
        Error {
            code,
            message: e.message.clone(),
            engine: Some(format!("{:?}", e.code)),
            statement: None,
        }
    }
}
