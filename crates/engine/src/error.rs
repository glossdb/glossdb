//! One enum of codes. The engine's own error is kept; its kind, not its wording, picks the code.

use duckdb_neo::error::DuckDBError as D;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// The engine refused a statement: the caller sends another.
    Statement,
    /// No connection is free, or the server stops. Nothing of the call ran: send it again.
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
    /// A commit of ours met another call's commit: nothing was committed, the same work is run again.
    pub conflict: bool,
}

impl Error {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Error {
            code,
            message: message.into(),
            engine: None,
            statement: None,
            conflict: false,
        }
    }
}

impl Error {
    /// For the error of a commit of ours: the engine's transaction error there is a conflict with another
    /// call's commit. On a statement the same kind means something else (no transaction is open, a write in a
    /// read-only one), so only a commit is read this way.
    #[must_use]
    pub fn at_commit(mut self) -> Self {
        self.conflict = self.engine.as_deref() == Some("DatabaseTransaction");
        self
    }
}

impl From<duckdb_neo::Error> for Error {
    fn from(e: duckdb_neo::Error) -> Self {
        let code = match e.code {
            D::RuntimeInterrupt => Code::Busy,
            D::RuntimeInternal | D::RuntimeFatal | D::RuntimeNullPointer | D::Api => Code::Internal,
            _ => Code::Statement,
        };
        Error {
            code,
            message: e.message.clone(),
            engine: Some(format!("{:?}", e.code)),
            statement: None,
            conflict: false,
        }
    }
}
