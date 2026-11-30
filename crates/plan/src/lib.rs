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

pub use bound::{Entry, Kind, Name, Statement};
pub use lineage::{Column, FactTable, Lineage, Source};

/// Why a plan was not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unread {
    /// The engine did not plan the statement, or could not write the
    /// plan out; in its words.
    #[error("{0}")]
    Engine(String),
    #[error("not the JSON of a plan: {0}")]
    Format(String),
    #[error("an operator this crate does not read: {0}")]
    Operator(String),
    #[error("an expression this crate does not read: {0}")]
    Expression(String),
    #[error("the plan is not laid out as expected: {0}")]
    Layout(String),
}

/// The statements of one `json_serialize_plan` result, in order.
pub fn statements(json: &str) -> Result<Vec<Statement>, Unread> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| Unread::Format(e.to_string()))?;
    bound::statements(&value)
}
