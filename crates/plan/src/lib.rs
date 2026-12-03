//! What a statement is, writes and reads, taken from the plan DuckDB
//! binds for it (`json_serialize_plan`). Nothing here reads a
//! statement's text.
//!
//! Two steps, kept apart:
//!
//! - [`bound`] reads DuckDB's JSON into Rust types. It is the only code
//!   that knows the JSON, so a DuckDB release that changes it changes
//!   this module and no other.
//! - [`lineage`] walks those types: for each column a query returns,
//!   the columns of lake tables and the stated facts that flow into its
//!   value, and what decides which rows there are.
//!
//! - [`parsed`] reads the tree DuckDB parses, for the one thing the
//!   plan cannot give: what a query that reads a file names.
//!
//! The plan names columns by position. A wrong reading would therefore
//! give wrong lineage without an error, so the crate refuses instead of
//! guessing: an operator, an expression or a join it does not know is
//! [`Unread`], an operator with an unexpected number of children is
//! [`Unread`], and a column reference whose type differs from the
//! column it lands on is [`Unread`].

pub mod bound;
pub mod lineage;
pub mod parsed;

pub use bound::{Entry, Kind, Name, PARTS, Reads, Statement};
pub use lineage::{Column, FactTable, Lineage, Source};
pub use parsed::Relation;

/// Why a plan was not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unread {
    /// The engine did not plan the statement; in its words.
    #[error("{0}")]
    Engine(String),
    /// The engine bound the statement and could not write its plan out;
    /// in its words. A scan of a file is the usual cause.
    #[error("{0}")]
    Unwritten(String),
    #[error("not the JSON of a plan: {0}")]
    Format(String),
    #[error("an operator this crate does not read: {0}")]
    Operator(String),
    #[error("an expression this crate does not read: {0}")]
    Expression(String),
    #[error("the plan is not laid out as expected: {0}")]
    Layout(String),
}

/// The error the engine put in place of a plan or a tree.
pub(crate) fn refused_by_engine(value: &serde_json::Value, neither: &str) -> Unread {
    let text = |key: &str| value.get(key).and_then(serde_json::Value::as_str);
    match (text("error_message"), text("error_type")) {
        (Some(message), Some("not implemented" | "invalid input")) => {
            Unread::Unwritten(message.to_string())
        }
        (Some(message), _) => Unread::Engine(message.to_string()),
        (None, _) => Unread::Format(neither.to_string()),
    }
}

/// The engine's JSON as a value, however deep: a read of views that
/// read views nests its plan further than a parser's usual limit, so
/// the limit is off and the stack grows with the depth.
pub(crate) fn json_of(json: &str) -> Result<serde_json::Value, Unread> {
    use serde_json::de::Deserializer;
    let mut read = Deserializer::from_str(json);
    read.disable_recursion_limit();
    let value = serde::Deserialize::deserialize(serde_stacker::Deserializer::new(&mut read))
        .map_err(|e: serde_json::Error| Unread::Format(e.to_string()))?;
    read.end().map_err(|e| Unread::Format(e.to_string()))?;
    Ok(value)
}

/// The statements of one `json_serialize_plan` result, in order.
pub fn statements(json: &str) -> Result<Vec<Statement>, Unread> {
    bound::statements(&json_of(json)?)
}
