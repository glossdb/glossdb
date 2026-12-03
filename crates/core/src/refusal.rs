//! Why a call was not done.

use glossdb_engine::EngineError;

#[derive(Debug, thiserror::Error)]
pub enum Refusal {
    /// The engine's own refusal, in its words.
    #[error("{0}")]
    Engine(String),
    /// A rule of this layer: `code` names it, `reason` says what to do.
    #[error("{reason}")]
    Rule { code: &'static str, reason: String },
    /// A statement of a call that was refused: nothing of the call is
    /// stored.
    #[error("statement {index} of {total} refused: {source}. Nothing of this call was stored.")]
    Statement {
        index: usize,
        total: usize,
        source: Box<Refusal>,
    },
}

impl Refusal {
    /// The rule a refusal names, where it is one of this layer's.
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Refusal::Rule { code, .. } => Some(code),
            Refusal::Statement { source, .. } => source.code(),
            Refusal::Engine(_) => None,
        }
    }
}

impl From<EngineError> for Refusal {
    fn from(e: EngineError) -> Self {
        let code = match &e {
            EngineError::Busy => "busy",
            EngineError::Paused => "paused",
            EngineError::Conflict(_) => "conflict",
            EngineError::Deadline => "deadline",
            EngineError::Stored(_) => "stored_unread",
            EngineError::Refused(_) | EngineError::Stopped => {
                return Refusal::Engine(e.to_string());
            }
        };
        Refusal::Rule {
            code,
            reason: e.to_string(),
        }
    }
}

pub(crate) fn refused(code: &'static str, reason: String) -> Refusal {
    Refusal::Rule { code, reason }
}
