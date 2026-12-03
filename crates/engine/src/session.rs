//! One connection to the engine, and what is asked of it.

use arrow::array::{RecordBatch, RecordBatchReader};
use arrow::datatypes::SchemaRef;
use arrow::ffi_stream::{FFI_ArrowArrayStream, RecordBatchStreamReader};
use duckdb_neo::connection::Connection;
use duckdb_neo::instance::Instance;
use duckdb_neo::query_result::StatementType;
use duckdb_neo::{Parameters, QueryParameter};

use std::sync::Arc;

use crate::{Commit, EngineError, LAKE, Stop};

/// A name as SQL writes it.
pub fn quote_name(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// A text as SQL writes it.
pub fn quote_text(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// A read's shape and rows.
#[derive(Debug, Clone)]
pub struct Rows {
    pub schema: SchemaRef,
    pub batches: Vec<RecordBatch>,
}

/// Every cell as text, NULL as `None`.
pub fn rows_as_text(batches: &[RecordBatch]) -> Vec<Vec<Option<String>>> {
    let options = arrow::util::display::FormatOptions::default();
    let mut out = Vec::new();
    for batch in batches {
        let formatters: Vec<_> = batch
            .columns()
            .iter()
            .filter_map(|c| {
                arrow::util::display::ArrayFormatter::try_new(c.as_ref(), &options).ok()
            })
            .collect();
        if formatters.len() != batch.num_columns() {
            continue;
        }
        for i in 0..batch.num_rows() {
            out.push(
                formatters
                    .iter()
                    .enumerate()
                    .map(|(c, f)| (!batch.column(c).is_null(i)).then(|| f.value(i).to_string()))
                    .collect(),
            );
        }
    }
    out
}

/// What the engine's parser calls a statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parsed {
    Select,
    Insert,
    Update,
    Delete,
    Merge,
    /// `CREATE` of a schema, a table, a view or a macro.
    Create,
    Alter,
    Drop,
    /// `SET`, `RESET` and `USE`.
    Set,
    Transaction,
    Pragma,
    Call,
    Copy,
    Attach,
    Detach,
    /// `INSTALL` and `LOAD`.
    Load,
    Export,
    Explain,
    Prepare,
    Execute,
    /// Anything else, by the parser's name for it.
    Other(&'static str),
}

impl From<StatementType> for Parsed {
    fn from(kind: StatementType) -> Parsed {
        match kind {
            StatementType::Select => Parsed::Select,
            StatementType::Insert => Parsed::Insert,
            StatementType::Update => Parsed::Update,
            StatementType::Delete => Parsed::Delete,
            StatementType::MergeInto => Parsed::Merge,
            StatementType::Create | StatementType::CreateFunc => Parsed::Create,
            StatementType::Alter => Parsed::Alter,
            StatementType::Drop => Parsed::Drop,
            StatementType::Set | StatementType::VariableSet => Parsed::Set,
            StatementType::Transaction => Parsed::Transaction,
            StatementType::Pragma => Parsed::Pragma,
            StatementType::Call => Parsed::Call,
            StatementType::Copy | StatementType::CopyDatabase => Parsed::Copy,
            StatementType::Attach => Parsed::Attach,
            StatementType::Detach => Parsed::Detach,
            StatementType::Load => Parsed::Load,
            StatementType::Export => Parsed::Export,
            StatementType::Explain => Parsed::Explain,
            StatementType::Prepare => Parsed::Prepare,
            StatementType::Execute => Parsed::Execute,
            StatementType::Vacuum => Parsed::Other("VACUUM"),
            StatementType::Analyze => Parsed::Other("ANALYZE"),
            _ => Parsed::Other("a statement of this kind"),
        }
    }
}

/// One statement of a text the engine split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    pub parsed: Parsed,
}

/// One connection, for one call. It is used on the thread it was made
/// on.
pub struct Session {
    conn: Connection,
    stop: Arc<Stop>,
}

impl Session {
    pub(crate) fn on(instance: &Instance, stop: Arc<Stop>) -> Result<Session, EngineError> {
        let conn = instance.connect()?;
        stop.arm(conn.interrupt_handle());
        Ok(Session { conn, stop })
    }

    /// A call that was asked to stop starts no further statement, and
    /// the statement the request interrupted says why.
    fn stopped<T>(&self, done: Result<T, EngineError>) -> Result<T, EngineError> {
        match (self.stop.asked(), done) {
            (Some(why), Err(_)) => Err(why),
            (_, done) => done,
        }
    }

    fn may_go_on(&self) -> Result<(), EngineError> {
        self.stop.asked().map_or(Ok(()), Err)
    }

    /// Run one statement for its effect.
    pub fn run(&self, sql: &str) -> Result<(), EngineError> {
        self.may_go_on()?;
        self.stopped((|| {
            self.conn.query(sql, Parameters::None)?.drain()?;
            Ok(())
        })())
    }

    /// A statement's shape and rows, with `$name` parameters bound as
    /// text.
    pub fn rows(&self, sql: &str, params: &[(&str, &str)]) -> Result<Rows, EngineError> {
        self.may_go_on()?;
        self.stopped(self.read(sql, params))
    }

    fn read(&self, sql: &str, params: &[(&str, &str)]) -> Result<Rows, EngineError> {
        let owned: Vec<(&str, String)> =
            params.iter().map(|(k, v)| (*k, (*v).to_string())).collect();
        let named: Vec<(&str, &dyn QueryParameter)> = owned
            .iter()
            .map(|(k, v)| (*k, v as &dyn QueryParameter))
            .collect();
        let parameters = if named.is_empty() {
            Parameters::None
        } else {
            Parameters::Named(&named)
        };
        let result = self.conn.arrow_query(sql, parameters, None)?;
        let stream = result.to_arrow_stream()?;
        // SAFETY: both structs are the Arrow C stream interface, `repr(C)`
        // with the same five fields in order. The reader releases the
        // stream when dropped, before `_collections` and before the
        // connection is used again.
        let (raw, _collections) = unsafe { stream.into_raw() };
        let ffi: FFI_ArrowArrayStream = unsafe { std::mem::transmute(raw) };
        let reader = RecordBatchStreamReader::try_new(ffi)?;
        let schema = reader.schema();
        let batches = reader.collect::<Result<Vec<_>, _>>()?;
        Ok(Rows { schema, batches })
    }

    /// A statement's rows as text.
    pub fn texts(
        &self,
        sql: &str,
        params: &[(&str, &str)],
    ) -> Result<Vec<Vec<Option<String>>>, EngineError> {
        self.rows(sql, params)
            .map(|rows| rows_as_text(&rows.batches))
    }

    /// The first cell of a statement's first row.
    pub fn text(&self, sql: &str, params: &[(&str, &str)]) -> Result<Option<String>, EngineError> {
        Ok(self
            .texts(sql, params)?
            .into_iter()
            .next()
            .and_then(|row| row.into_iter().next().flatten()))
    }

    /// The statements of a text, as the engine's parser splits them. A
    /// text it cannot parse is refused; the transaction stays usable.
    pub fn pieces(&self, sql: &str) -> Result<Vec<Piece>, EngineError> {
        self.conn
            .parse_inspect(sql)?
            .map(|statement| {
                let statement = statement?;
                Ok(Piece {
                    text: statement.get_text()?.to_string(),
                    parsed: statement.get_type()?.into(),
                })
            })
            .collect()
    }

    /// The plan the engine binds for a statement, as JSON
    /// (`json_serialize_plan`). The statement is not run.
    pub fn plan(&self, sql: &str) -> Result<String, EngineError> {
        self.text("SELECT json_serialize_plan($sql)", &[("sql", sql)])?
            .ok_or_else(|| EngineError::Refused("the engine returned no plan".into()))
    }

    /// The tree the engine parses for a query, as JSON
    /// (`json_serialize_sql`).
    pub fn parsed(&self, sql: &str) -> Result<String, EngineError> {
        self.text("SELECT json_serialize_sql($sql)", &[("sql", sql)])?
            .ok_or_else(|| EngineError::Refused("the engine returned no tree".into()))
    }

    /// Commit the open transaction with who and why.
    pub fn commit(&self, commit: &Commit) -> Result<(), EngineError> {
        let extra = commit.results_of.map_or(String::new(), |of| {
            format!(", extra_info => '{{\"results_of\": {of}}}'")
        });
        self.run(&format!(
            "CALL {LAKE}.set_commit_message({}, {}{extra})",
            quote_text(&commit.author),
            quote_text(&commit.message)
        ))?;
        self.run("COMMIT")
    }

    /// The lake's newest snapshot where it is a write whose checks and
    /// measures were not stored after it.
    pub fn unmeasured(&self) -> Result<Option<i64>, EngineError> {
        Ok(self
            .text(
                &format!(
                    "SELECT snapshot_id::VARCHAR FROM {LAKE}.snapshots() \
                     WHERE author IS NOT NULL AND commit_extra_info IS NULL \
                       AND snapshot_id = (SELECT max(snapshot_id) FROM {LAKE}.snapshots())"
                ),
                &[],
            )?
            .and_then(|id| id.parse().ok()))
    }

    /// The lake's newest snapshot.
    pub fn snapshot(&self) -> Result<Option<i64>, EngineError> {
        Ok(self
            .text(
                &format!("SELECT max(snapshot_id) FROM {LAKE}.snapshots()"),
                &[],
            )?
            .and_then(|s| s.parse().ok()))
    }
}
