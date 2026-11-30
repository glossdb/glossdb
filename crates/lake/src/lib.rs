//! The engine of glossdb: DuckDB with DuckLake as they ship, and nothing
//! of ours loaded into them. This crate is what the interfaces call.
//!
//! - **One call is one transaction.** Its statements run in order; a
//!   refusal rolls all of them back.
//! - **A write carries a reason.** The caller and the reason are written
//!   to the lake's snapshot, and the lake refuses a commit without them.
//! - **A comment is a set of stated facts.** A JSON object, each key a
//!   declared property whose value fits the property's shape. It is
//!   checked before the commit, on the state the call leaves behind.
//! - **The ledger keeps every stated fact** with who stated it and why.
//!   An agent does not replace what a person stated.
//! - **A check is a view** whose comment carries `check`. Its rows break
//!   its rule. Each is run after a write and its count stored with the
//!   snapshot.
//!
//! Every DuckDB call is synchronous, so a call runs on the blocking pool.

#![warn(clippy::unwrap_used)]
#![warn(
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation
)]

pub mod text;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use arrow::array::{RecordBatch, RecordBatchReader};
use arrow::datatypes::SchemaRef;
use arrow::ffi_stream::{FFI_ArrowArrayStream, RecordBatchStreamReader};
use duckdb_neo::connection::Connection;
use duckdb_neo::environment::{Environment, StorageLocation};
use duckdb_neo::instance::{AttachBuilder, Instance, InstanceBuilder};
use duckdb_neo::{Parameters, QueryParameter};

use text::{is_read, is_use, split_statements, words};

/// The lake's name in the engine.
pub const LAKE: &str = "lake";
/// The schema of the ledger and what belongs to it.
pub const LEDGER: &str = "gloss";
/// Rows of a read an interface ships unless it says otherwise.
pub const DEFAULT_ROW_CAP: usize = 200;

// -- who is speaking ---------------------------------------------------

/// The kind of caller. The interface says it, never the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActorKind {
    Agent,
    Person,
}

impl ActorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ActorKind::Agent => "agent",
            ActorKind::Person => "person",
        }
    }
}

/// Who a call speaks as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actor {
    pub kind: ActorKind,
    pub id: String,
}

impl Actor {
    /// The author a snapshot records: `agent:<id>` or `person:<id>`.
    pub fn author(&self) -> String {
        format!("{}:{}", self.kind.as_str(), self.id)
    }
}

/// The caller an interface stamped on a request.
#[derive(Debug, Clone)]
pub struct Caller(pub Actor);

// -- the refusal -------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum LakeError {
    /// The engine's own refusal, in its words.
    #[error("{0}")]
    Engine(String),
    /// A rule of this layer: `code` names it, `reason` says what to do.
    #[error("{reason}")]
    Refused { code: &'static str, reason: String },
    /// A statement of a call that was refused: nothing of the call is
    /// stored.
    #[error("statement {index} of {total} refused: {source}. Nothing of this call was stored.")]
    Statement {
        index: usize,
        total: usize,
        source: Box<LakeError>,
    },
    #[error("no schema `{0}` in the lake")]
    UnknownSchema(String),
}

impl LakeError {
    fn engine(e: impl std::fmt::Display) -> LakeError {
        LakeError::Engine(e.to_string())
    }

    /// The rule a refusal names, where it is one of this layer's.
    pub fn code(&self) -> Option<&'static str> {
        match self {
            LakeError::Refused { code, .. } => Some(code),
            LakeError::Statement { source, .. } => source.code(),
            LakeError::UnknownSchema(_) => Some("unknown_schema"),
            LakeError::Engine(_) => None,
        }
    }
}

impl From<duckdb_neo::Error> for LakeError {
    fn from(e: duckdb_neo::Error) -> Self {
        LakeError::engine(e)
    }
}

impl From<arrow::error::ArrowError> for LakeError {
    fn from(e: arrow::error::ArrowError) -> Self {
        LakeError::engine(e)
    }
}

fn refused(code: &'static str, reason: String) -> LakeError {
    LakeError::Refused { code, reason }
}

// -- the outcome -------------------------------------------------------

/// What one statement produced.
#[derive(Debug)]
pub enum Outcome {
    Done(String),
    Rows {
        schema: SchemaRef,
        batches: Vec<RecordBatch>,
        truncated: bool,
    },
}

/// One check as run after a write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// `schema.view`
    pub view: String,
    /// The rows that break the rule; none where the view could not run.
    pub broken_rows: Option<u64>,
    pub error: Option<String>,
}

/// One measure of a table or a column that a write moved.
#[derive(Debug, Clone, PartialEq)]
pub struct Moved {
    /// `schema.table` or `schema.table.column`
    pub subject: String,
    pub measure: String,
    pub before: Option<f64>,
    pub now: Option<f64>,
}

/// What a call left behind.
#[derive(Debug)]
pub struct Called {
    pub outcomes: Vec<Outcome>,
    /// The snapshot the call committed; none for a call that only read.
    pub snapshot: Option<i64>,
    /// Facts the call stated or withdrew, as rows of the ledger.
    pub stated: usize,
    /// Comments the call would have lost by replacing a table or a view,
    /// and that were put back.
    pub carried_over: usize,
    /// Every check, as run after the commit; empty for a read.
    pub checks: Vec<Check>,
    /// The measures that differ from the write before; empty for a read.
    pub moved: Vec<Moved>,
}

// -- the plane ---------------------------------------------------------

/// Where the lake is.
#[derive(Debug, Clone)]
pub struct Config {
    /// The lake's catalog: a path to a `.ducklake` file, or a
    /// `ducklake:` URI.
    pub catalog: String,
    /// The lake's data path.
    pub warehouse: String,
    /// Where DuckDB's own extensions are installed; none, its default.
    pub extension_dir: Option<std::path::PathBuf>,
    pub row_cap: usize,
    pub memory_limit_mb: Option<u64>,
}

impl Config {
    /// One directory that holds the catalog and the lake's files.
    pub fn directory(workspace: &Path) -> Config {
        Config {
            catalog: workspace.join("catalog.ducklake").display().to_string(),
            warehouse: workspace.join("warehouse").display().to_string(),
            extension_dir: None,
            row_cap: DEFAULT_ROW_CAP,
            memory_limit_mb: None,
        }
    }
}

/// The lake, open: one DuckDB instance.
pub struct Plane {
    _environment: Environment,
    instance: Arc<Instance>,
    config: Config,
}

impl std::fmt::Debug for Plane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Plane")
            .field("config", &self.config)
            .finish()
    }
}

fn quote_name(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn quote_text(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// Run one statement for its effect.
fn run(conn: &Connection, sql: &str) -> Result<(), LakeError> {
    conn.query(sql, Parameters::None)
        .map_err(LakeError::engine)?
        .drain()?;
    Ok(())
}

/// A query's shape and rows through the Arrow C stream the engine
/// exports, with `$name` parameters bound as text.
fn rows(
    conn: &Connection,
    sql: &str,
    params: &[(&str, &str)],
) -> Result<(SchemaRef, Vec<RecordBatch>), LakeError> {
    let owned: Vec<(&str, String)> = params.iter().map(|(k, v)| (*k, (*v).to_string())).collect();
    let named: Vec<(&str, &dyn QueryParameter)> = owned
        .iter()
        .map(|(k, v)| (*k, v as &dyn QueryParameter))
        .collect();
    let parameters = if named.is_empty() {
        Parameters::None
    } else {
        Parameters::Named(&named)
    };
    let result = conn
        .arrow_query(sql, parameters, None)
        .map_err(LakeError::engine)?;
    let stream = result.to_arrow_stream()?;
    // SAFETY: both structs are the Arrow C stream interface, `repr(C)`
    // with the same five fields in order. The reader releases the stream
    // when dropped, before `_collections` and before the connection is
    // used again.
    let (raw, _collections) = unsafe { stream.into_raw() };
    let ffi: FFI_ArrowArrayStream = unsafe { std::mem::transmute(raw) };
    let reader = RecordBatchStreamReader::try_new(ffi)?;
    let schema = reader.schema();
    let batches = reader
        .collect::<Result<Vec<_>, _>>()
        .map_err(LakeError::engine)?;
    Ok((schema, batches))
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

/// A read's rows as text.
fn text_rows(
    conn: &Connection,
    sql: &str,
    params: &[(&str, &str)],
) -> Result<Vec<Vec<Option<String>>>, LakeError> {
    rows(conn, sql, params).map(|(_, batches)| rows_as_text(&batches))
}

/// Cut `batches` at `cap` rows; says whether it cut.
fn cut(batches: Vec<RecordBatch>, cap: usize) -> (Vec<RecordBatch>, bool) {
    let mut kept = Vec::new();
    let mut shipped = 0usize;
    let mut truncated = false;
    for batch in batches {
        if shipped >= cap {
            truncated |= batch.num_rows() > 0;
            continue;
        }
        let room = cap - shipped;
        if batch.num_rows() > room {
            kept.push(batch.slice(0, room));
            shipped += room;
            truncated = true;
        } else {
            shipped += batch.num_rows();
            kept.push(batch);
        }
    }
    (kept, truncated)
}

/// The ledger's tables, the one property the layer itself reads, and the
/// macro a query uses to take a stated fact. Run once, on a lake that
/// does not hold the ledger yet.
const LEDGER_SQL: &[&str] = &[
    "CREATE SCHEMA gloss",
    // a property: a key a comment may carry, and the shape of its value
    // as DuckDB writes a structure (`"VARCHAR"`, `{"x":"DOUBLE"}`); no
    // shape admits any JSON value
    //
    // Every table a caller writes closes with who wrote the row and when
    // (`actor_kind`, `actor`, `stated_at`), and most open with an `id`.
    // A caller leaves those out; the server fills them before the commit
    // (STAMPED).
    "CREATE TABLE gloss.property (name VARCHAR, shape VARCHAR, description VARCHAR, \
     actor_kind VARCHAR, actor VARCHAR, stated_at TIMESTAMPTZ)",
    // the ledger: every fact as it was stated or withdrawn (value NULL),
    // with the reason its comment gave
    "CREATE TABLE gloss.statement (id VARCHAR, subject VARCHAR, key VARCHAR, value VARCHAR, \
     reason VARCHAR, decision_id VARCHAR, actor_kind VARCHAR, actor VARCHAR, \
     stated_at TIMESTAMPTZ)",
    "CREATE TABLE gloss.relationship (id VARCHAR, from_table VARCHAR, from_columns VARCHAR[], \
     to_table VARCHAR, to_columns VARCHAR[], note VARCHAR, \
     actor_kind VARCHAR, actor VARCHAR, stated_at TIMESTAMPTZ)",
    "CREATE TABLE gloss.question (id VARCHAR, subjects VARCHAR[], question VARCHAR, \
     alternatives VARCHAR[], evidence VARCHAR, assumed VARCHAR, \
     actor_kind VARCHAR, actor VARCHAR, stated_at TIMESTAMPTZ)",
    "CREATE TABLE gloss.decision (id VARCHAR, question_id VARCHAR, answer VARCHAR, note VARCHAR, \
     actor_kind VARCHAR, actor VARCHAR, stated_at TIMESTAMPTZ)",
    // an approval is of a subject as it stood at a snapshot
    "CREATE TABLE gloss.approval (id VARCHAR, subject VARCHAR, note VARCHAR, snapshot_id BIGINT, \
     actor_kind VARCHAR, actor VARCHAR, stated_at TIMESTAMPTZ)",
    "CREATE TABLE gloss.check_result (check_view VARCHAR, rule VARCHAR, snapshot_id BIGINT, \
     broken_rows BIGINT, sample VARCHAR, error VARCHAR, checked_at TIMESTAMPTZ)",
    // a measurement: one number about a table or a column as a write
    // left it. The subject is named as in the ledger.
    "CREATE TABLE gloss.measurement (subject VARCHAR, measure VARCHAR, snapshot_id BIGINT, \
     value DOUBLE, measured_at TIMESTAMPTZ)",
    // drift: a measurement that differs from the one before it. The
    // snapshot is the write that moved it; the ledger's rows of that
    // snapshot are the facts the write stated.
    "CREATE VIEW gloss.drift AS \
     SELECT subject, measure, snapshot_id, snapshot_before, before, value, value - before AS change \
     FROM (SELECT subject, measure, snapshot_id, value, lag(value) OVER w AS before, \
                  lag(snapshot_id) OVER w AS snapshot_before, row_number() OVER w AS nth \
           FROM lake.gloss.measurement \
           WINDOW w AS (PARTITION BY subject, measure ORDER BY snapshot_id)) \
     WHERE nth > 1 AND value IS DISTINCT FROM before",
    // the newest value of one measure of one subject, for a check to read
    "CREATE MACRO gloss.measured(s, m) AS (SELECT value FROM lake.gloss.measurement \
     WHERE subject = s AND measure = m ORDER BY snapshot_id DESC LIMIT 1)",
    "INSERT INTO gloss.property VALUES ('check', '{\"rule\":\"VARCHAR\"}', \
     'On a view: each row it returns breaks the rule stated here. It is run after every write \
and its count stored with the snapshot.', 'server', 'glossdb', now())",
    // the newest stated value of one key on one subject, for a query to read
    "CREATE MACRO gloss.fact(s, k) AS (SELECT value::JSON FROM lake.gloss.statement \
     WHERE subject = s AND key = k ORDER BY stated_at DESC LIMIT 1)",
];

/// The key of a comment that says why its facts are so. It is no
/// property: it goes with each fact into the ledger.
const REASON: &str = "reason";

/// The key of a comment that names the decision of a person its facts
/// rest on. It is no property either: the ledger keeps it with each fact,
/// and a fact that rests on a decision counts as a person's.
const DECISION: &str = "decision";

/// Whether a comment's key is one of its own and no property.
fn reserved(key: &str) -> bool {
    key == REASON || key == DECISION
}

/// The tables a caller writes and the server stamps: whether the table
/// has an `id`, and whether it records the snapshot the caller saw.
const STAMPED: &[(&str, bool, bool)] = &[
    ("property", false, false),
    ("relationship", true, false),
    ("question", true, false),
    ("decision", true, false),
    ("approval", true, true),
];

/// The tables only the server or a person writes.
const KEPT: &[(&str, &str)] = &[
    (
        "STATEMENT",
        "the ledger is written by the server, from the comments a call leaves",
    ),
    (
        "CHECK_RESULT",
        "check results are written by the server after each write",
    ),
    (
        "MEASUREMENT",
        "measurements are written by the server after each write",
    ),
    ("DRIFT", "it is the server's view of the measurements"),
    ("DECISION", "a decision is a person's"),
    ("APPROVAL", "an approval is a person's"),
];

/// What no caller runs here, and why: the call is the transaction, and
/// the engine's own switches are the server's.
fn closed(statement: &str) -> Option<String> {
    let words = words(statement);
    let first = words.first().map(String::as_str).unwrap_or("");
    let second = words.get(1).map(String::as_str).unwrap_or("");
    let why = match (first, second) {
        ("BEGIN" | "START" | "COMMIT" | "ROLLBACK" | "ABORT" | "END", _) => {
            "a call is one transaction: it commits when every statement ran and every rule held"
        }
        ("PRAGMA", _) if statement.contains('(') => return None,
        ("SET" | "RESET" | "PRAGMA", _) => "the engine's settings are the server's",
        ("ATTACH" | "DETACH", _) => "what the engine attaches is the server's",
        ("INSTALL" | "LOAD" | "FORCE", _) => "the engine's extensions are the server's",
        ("CALL", _) => "the lake's options and its commit message are the server's",
        ("EXPORT" | "IMPORT", "DATABASE") => "the lake stays where it is",
        ("COPY", _) if words.iter().any(|w| w == "TO") => "data does not leave through a statement",
        _ => return None,
    };
    Some(format!("`{first}` is not run here: {why}"))
}

/// A write an agent may not make: to a table the server or a person keeps.
fn kept(statement: &str) -> Option<String> {
    let words = words(statement);
    let deletes = words.first().is_some_and(|w| w == "DELETE");
    let written = |i: usize| {
        i > 0
            && match words[i - 1].as_str() {
                "INTO" | "UPDATE" | "TABLE" | "VIEW" | "EXISTS" | "TRUNCATE" | "COLUMN" => true,
                "FROM" => deletes,
                _ => false,
            }
    };
    KEPT.iter()
        .find(|(table, _)| {
            (0..words.len().saturating_sub(1))
                .any(|i| words[i] == "GLOSS" && words[i + 1] == *table && written(i))
        })
        .map(|(table, why)| {
            format!(
                "gloss.{} is not an agent's to write: {why}",
                table.to_ascii_lowercase()
            )
        })
}

/// The lake's newest snapshot.
fn newest_snapshot(conn: &Connection) -> Option<i64> {
    text_rows(
        conn,
        &format!("SELECT max(snapshot_id) FROM {LAKE}.snapshots()"),
        &[],
    )
    .ok()?
    .first()?
    .first()?
    .as_deref()?
    .parse()
    .ok()
}

/// Every comment in the lake outside the ledger's schema, by subject:
/// `schema`, `schema.table`, `schema.view`, `schema.table.column`.
fn comments(conn: &Connection) -> Result<BTreeMap<String, String>, LakeError> {
    let sql = format!(
        "SELECT schema_name || '.' || table_name || '.' || column_name, comment FROM duckdb_columns() \
           WHERE database_name = '{LAKE}' AND schema_name <> '{LEDGER}' AND comment IS NOT NULL \
         UNION ALL SELECT schema_name || '.' || table_name, comment FROM duckdb_tables() \
           WHERE database_name = '{LAKE}' AND schema_name <> '{LEDGER}' AND comment IS NOT NULL \
         UNION ALL SELECT schema_name || '.' || view_name, comment FROM duckdb_views() \
           WHERE database_name = '{LAKE}' AND schema_name <> '{LEDGER}' AND NOT internal AND comment IS NOT NULL \
         UNION ALL SELECT schema_name, comment FROM duckdb_schemas() \
           WHERE database_name = '{LAKE}' AND schema_name <> '{LEDGER}' AND comment IS NOT NULL"
    );
    Ok(text_rows(conn, &sql, &[])?
        .into_iter()
        .filter_map(|row| match row.as_slice() {
            [Some(subject), Some(comment)] => Some((subject.clone(), comment.clone())),
            _ => None,
        })
        .collect())
}

/// Every table and view of the lake outside the ledger's schema, by
/// `schema.name`: its kind and the engine's id for it. A table or a view
/// that a call replaces is a new object with a new id.
fn objects(conn: &Connection) -> Result<BTreeMap<String, (&'static str, String)>, LakeError> {
    let sql = format!(
        "SELECT 'TABLE', schema_name || '.' || table_name, table_oid::VARCHAR FROM duckdb_tables() \
           WHERE database_name = '{LAKE}' AND schema_name <> '{LEDGER}' \
         UNION ALL SELECT 'VIEW', schema_name || '.' || view_name, view_oid::VARCHAR FROM duckdb_views() \
           WHERE database_name = '{LAKE}' AND schema_name <> '{LEDGER}' AND NOT internal"
    );
    Ok(text_rows(conn, &sql, &[])?
        .into_iter()
        .filter_map(|row| match row.as_slice() {
            [Some(kind), Some(name), Some(id)] => Some((
                name.clone(),
                (if kind == "VIEW" { "VIEW" } else { "TABLE" }, id.clone()),
            )),
            _ => None,
        })
        .collect())
}

/// The comments a call lost by replacing a table or a view, put back: a
/// replaced object is a new one, and the engine gives it no comment. A
/// comment on the object, or on a column the new object still has,
/// carries over unless the call wrote one itself. A comment the call
/// removed from an object it did not replace stays removed.
fn carry_over(
    conn: &Connection,
    before: &BTreeMap<String, String>,
    made: &BTreeMap<String, (&'static str, String)>,
) -> Result<usize, LakeError> {
    let now = objects(conn)?;
    let after = comments(conn)?;
    let mut carried = 0;
    for (subject, comment) in before {
        if after.contains_key(subject) {
            continue;
        }
        let parts: Vec<&str> = subject.split('.').collect();
        let (object, column) = match parts.as_slice() {
            [schema, name] => (format!("{schema}.{name}"), None),
            [schema, name, column] => (format!("{schema}.{name}"), Some(*column)),
            _ => continue,
        };
        let (Some((_, was)), Some((kind, is))) = (made.get(&object), now.get(&object)) else {
            continue;
        };
        if was == is {
            continue;
        }
        let quoted = object
            .split('.')
            .map(quote_name)
            .collect::<Vec<_>>()
            .join(".");
        let target = match column {
            None => format!("{kind} {LAKE}.{quoted}"),
            Some(column) => {
                let has = text_rows(
                    conn,
                    &format!(
                        "SELECT 1 FROM duckdb_columns() WHERE database_name = '{LAKE}' \
                         AND schema_name || '.' || table_name = $object AND column_name = $column"
                    ),
                    &[("object", &object), ("column", column)],
                )?;
                if has.is_empty() {
                    continue;
                }
                format!("COLUMN {LAKE}.{quoted}.{}", quote_name(column))
            }
        };
        run(
            conn,
            &format!("COMMENT ON {target} IS {}", quote_text(comment)),
        )?;
        carried += 1;
    }
    Ok(carried)
}

/// A comment's facts: its keys and values where it is a JSON object.
fn facts(comment: &str) -> Option<serde_json::Map<String, serde_json::Value>> {
    match serde_json::from_str(comment) {
        Ok(serde_json::Value::Object(map)) => Some(map),
        _ => None,
    }
}

/// The declared properties and their shapes, as the open transaction
/// sees them: a property declared earlier in the call counts.
fn properties(conn: &Connection) -> Result<BTreeMap<String, Option<String>>, LakeError> {
    Ok(text_rows(
        conn,
        &format!("SELECT name, shape FROM {LAKE}.{LEDGER}.property"),
        &[],
    )?
    .into_iter()
    .filter_map(|row| match row.as_slice() {
        [Some(name), shape] => Some((name.clone(), shape.clone())),
        _ => None,
    })
    .collect())
}

/// One fact the call changed: stated anew, or withdrawn, with the
/// reason its comment gives.
struct Change {
    subject: String,
    key: String,
    value: Option<serde_json::Value>,
    reason: Option<String>,
    decision: Option<String>,
}

/// A comment's reason: the text under `reason`, where it says something.
fn reason_of(facts: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    facts
        .get(REASON)
        .and_then(|r| r.as_str())
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(str::to_string)
}

/// One changed key of one comment, checked: a declared property, its
/// value in the property's shape.
fn checked(
    conn: &Connection,
    declared: &BTreeMap<String, Option<String>>,
    subject: &str,
    key: &str,
    value: &serde_json::Value,
) -> Result<(), LakeError> {
    let Some(shape) = declared.get(key) else {
        let names: Vec<&str> = declared.keys().map(String::as_str).collect();
        return Err(refused(
            "undeclared_property",
            format!(
                "the comment on {subject} carries the key `{key}`, which is not a declared \
                 property (declared: {}). Declare it first, in this call or before: \
                 INSERT INTO gloss.property (name, shape, description) VALUES ('{key}', '<shape>', \
                 '<what it states>'); \
                 a shape is written as DuckDB writes a structure, for example '\"VARCHAR\"' or \
                 '{{\"<field>\":\"DOUBLE\"}}', or NULL for any value.",
                names.join(", ")
            ),
        ));
    };
    let Some(shape) = shape else {
        return Ok(());
    };
    let value_text = value.to_string();
    rows(
        conn,
        "SELECT json_transform_strict($value::JSON, $shape)",
        &[("value", &value_text), ("shape", shape)],
    )
    .map(|_| ())
    .map_err(|e| {
        refused(
            "wrong_shape",
            format!(
                "`{key}` on {subject} does not fit its shape {shape}: {e}. \
                 The shape is in gloss.property."
            ),
        )
    })
}

/// What the call changed in the comments, checked: each changed comment
/// is a JSON object, each changed key a declared property, each value in
/// its shape, and an agent replaces nothing a person stated.
fn changes(
    conn: &Connection,
    actor: &Actor,
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) -> Result<Vec<Change>, LakeError> {
    let declared = properties(conn)?;
    let mut out = Vec::new();
    for (subject, comment) in after {
        if before.get(subject) == Some(comment) {
            continue;
        }
        let Some(new) = facts(comment) else {
            return Err(refused(
                "comment_not_facts",
                format!(
                    "the comment on {subject} is not a JSON object. A comment holds stated facts \
                     by key: '{{\"<property>\": <value>}}'. Write it that way and send the call \
                     again."
                ),
            ));
        };
        let old = before
            .get(subject)
            .and_then(|c| facts(c))
            .unwrap_or_default();
        let reason = reason_of(&new);
        let decision = decision_of(conn, subject, &new)?;
        // a comment that names a decision it did not name before restates
        // its facts: a value a person confirmed is a statement too
        let decided_anew = decision.is_some() && old.get(DECISION) != new.get(DECISION);
        let from = out.len();
        for (key, value) in new.iter().filter(|(k, _)| !reserved(k)) {
            if old.get(key) == Some(value) && !decided_anew {
                continue;
            }
            checked(conn, &declared, subject, key, value)?;
            out.push(Change {
                subject: subject.clone(),
                key: key.clone(),
                value: Some(value.clone()),
                reason: reason.clone(),
                decision: decision.clone(),
            });
        }
        for key in old.keys().filter(|k| !reserved(k) && !new.contains_key(*k)) {
            out.push(Change {
                subject: subject.clone(),
                key: key.clone(),
                value: None,
                reason: reason.clone(),
                decision: decision.clone(),
            });
        }
        if out.len() > from && reason.is_none() {
            return Err(refused(
                "no_reason_on_comment",
                format!(
                    "the comment on {subject} states facts and gives no reason. Add the key \
                     `reason` to it: one sentence on why these facts are so, or where they come \
                     from: '{{\"<property>\": <value>, \"reason\": \"<why>\"}}'. It is kept with \
                     each fact."
                ),
            ));
        }
    }
    // a comment that is gone: its facts are withdrawn
    for (subject, comment) in before {
        if after.contains_key(subject) {
            continue;
        }
        for key in facts(comment)
            .unwrap_or_default()
            .keys()
            .filter(|k| !reserved(k))
        {
            out.push(Change {
                subject: subject.clone(),
                key: key.clone(),
                value: None,
                reason: None,
                decision: None,
            });
        }
    }
    if actor.kind == ActorKind::Agent {
        for change in &out {
            stated_by_a_person(conn, change)?;
        }
    }
    Ok(out)
}

/// The decision a comment names under `decision`, where it names one:
/// it is a row of `gloss.decision`.
fn decision_of(
    conn: &Connection,
    subject: &str,
    facts: &serde_json::Map<String, serde_json::Value>,
) -> Result<Option<String>, LakeError> {
    let Some(named) = facts.get(DECISION) else {
        return Ok(None);
    };
    let id = named.as_str().unwrap_or_default();
    let known = text_rows(
        conn,
        &format!("SELECT 1 FROM {LAKE}.{LEDGER}.decision WHERE id = $id"),
        &[("id", id)],
    )?;
    if known.is_empty() {
        return Err(refused(
            "unknown_decision",
            format!(
                "the comment on {subject} names the decision {named}, and gloss.decision holds no \
                 row with that id. `decision` is the id of the person's decision these facts rest \
                 on (SELECT id, question_id, answer FROM gloss.decision); leave the key out where \
                 there is none."
            ),
        ));
    }
    Ok(Some(id.to_string()))
}

/// Refuses a change to a fact that is a person's: stated by one, or
/// resting on a person's decision. A change that itself names a
/// decision carries a person's word and passes.
fn stated_by_a_person(conn: &Connection, change: &Change) -> Result<(), LakeError> {
    if change.decision.is_some() {
        return Ok(());
    }
    let last = text_rows(
        conn,
        &format!(
            "SELECT CASE WHEN decision_id IS NOT NULL THEN 'person' ELSE actor_kind END, \
                    coalesce('decision ' || decision_id, actor) FROM {LAKE}.{LEDGER}.statement \
             WHERE subject = $subject AND key = $key AND value IS NOT NULL \
             ORDER BY stated_at DESC LIMIT 1"
        ),
        &[("subject", &change.subject), ("key", &change.key)],
    )?;
    match last.first().map(Vec::as_slice) {
        Some([Some(kind), who]) if kind == ActorKind::Person.as_str() => Err(refused(
            "stated_by_a_person",
            format!(
                "`{}` on {} is a person's ({}). An agent does not replace it: put the question \
                 to them (INSERT INTO gloss.question) and leave the comment as it is. Where a \
                 person has decided since, name that decision in the comment under `decision`.",
                change.key,
                change.subject,
                who.as_deref().unwrap_or("unnamed")
            ),
        )),
        _ => Ok(()),
    }
}

/// The changes as rows of the ledger, each with its comment's reason; a
/// fact withdrawn with its comment takes the call's.
fn record(
    conn: &Connection,
    actor: &Actor,
    call_reason: &str,
    changes: &[Change],
) -> Result<(), LakeError> {
    for change in changes {
        let value = change.value.as_ref().map(serde_json::Value::to_string);
        let sql = format!(
            "INSERT INTO {LAKE}.{LEDGER}.statement VALUES (uuid()::VARCHAR, $subject, $key, {}, \
             $reason, {}, $kind, $actor, now())",
            if value.is_some() { "$value" } else { "NULL" },
            change
                .decision
                .as_deref()
                .map_or("NULL".to_string(), quote_text)
        );
        let mut params: Vec<(&str, &str)> = vec![
            ("subject", &change.subject),
            ("key", &change.key),
            ("kind", actor.kind.as_str()),
            ("actor", &actor.id),
            ("reason", change.reason.as_deref().unwrap_or(call_reason)),
        ];
        if let Some(value) = &value {
            params.push(("value", value));
        }
        rows(conn, &sql, &params)?;
    }
    Ok(())
}

/// The rows a caller wrote without saying who and when, stamped: an id
/// where the table has one, the caller, the time, and for an approval
/// the snapshot the caller saw.
fn stamp(conn: &Connection, actor: &Actor, seen: Option<i64>) -> Result<(), LakeError> {
    for (table, has_id, has_snapshot) in STAMPED {
        let mut set = String::from("actor_kind = $kind, actor = $actor, stated_at = now()");
        if *has_id {
            set.push_str(", id = coalesce(id, uuid()::VARCHAR)");
        }
        if *has_snapshot && let Some(seen) = seen {
            set.push_str(&format!(", snapshot_id = coalesce(snapshot_id, {seen})"));
        }
        rows(
            conn,
            &format!("UPDATE {LAKE}.{LEDGER}.{table} SET {set} WHERE stated_at IS NULL"),
            &[("kind", actor.kind.as_str()), ("actor", &actor.id)],
        )?;
    }
    Ok(())
}

/// The declared properties as the call leaves them: each name once, and
/// none named like the comment's own key.
fn declared_once(conn: &Connection) -> Result<(), LakeError> {
    let twice = text_rows(
        conn,
        &format!(
            "SELECT name FROM {LAKE}.{LEDGER}.property GROUP BY name HAVING count(*) > 1 \
             ORDER BY name LIMIT 1"
        ),
        &[],
    )?;
    if let Some(name) = twice.first().and_then(|r| r.first().cloned().flatten()) {
        return Err(refused(
            "property_declared_twice",
            format!(
                "the property `{name}` is declared already. Read it (SELECT name, shape, \
                 description FROM gloss.property WHERE name = '{name}') and use it, or change it \
                 with UPDATE gloss.property."
            ),
        ));
    }
    let reserved = text_rows(
        conn,
        &format!(
            "SELECT name FROM {LAKE}.{LEDGER}.property WHERE name IN ('{REASON}', '{DECISION}')"
        ),
        &[],
    )?;
    if let Some(name) = reserved.first().and_then(|r| r.first().cloned().flatten()) {
        return Err(refused(
            "reserved_property",
            format!(
                "`{name}` is a key of every comment (`{REASON}`: why its facts are so; \
                 `{DECISION}`: the person's decision they rest on). It is not declared as a \
                 property."
            ),
        ));
    }
    Ok(())
}

/// Every view whose comment carries `check`: schema, name, rule.
fn check_views(conn: &Connection) -> Vec<Vec<Option<String>>> {
    text_rows(
        conn,
        &format!(
            "SELECT schema_name, view_name, comment::JSON->'check'->>'rule' FROM duckdb_views() \
             WHERE database_name = '{LAKE}' AND NOT internal AND comment IS NOT NULL \
               AND json_valid(comment) AND json_exists(comment::JSON, '$.check') \
             ORDER BY 1, 2"
        ),
        &[],
    )
    .unwrap_or_default()
}

/// The checks, run: the rows each returns break its rule.
fn count_checks(
    conn: &Connection,
    listed: Vec<Vec<Option<String>>>,
) -> Vec<(Check, String, Option<String>)> {
    let mut checks = Vec::new();
    for row in listed {
        let [Some(schema), Some(view), rule] = row.as_slice() else {
            continue;
        };
        let name = format!("{schema}.{view}");
        let from = format!("{LAKE}.{}.{}", quote_name(schema), quote_name(view));
        let check = match text_rows(conn, &format!("SELECT count(*) FROM {from}"), &[]) {
            Ok(rows) => Check {
                view: name,
                broken_rows: rows
                    .first()
                    .and_then(|r| r.first().cloned().flatten())
                    .and_then(|n| n.parse().ok()),
                error: None,
            },
            Err(e) => Check {
                view: name,
                broken_rows: None,
                error: Some(e.to_string()),
            },
        };
        checks.push((check, from, rule.clone()));
    }
    checks
}

/// The types whose values add up.
const NUMERIC: &[&str] = &[
    "TINYINT",
    "SMALLINT",
    "INTEGER",
    "BIGINT",
    "HUGEINT",
    "UTINYINT",
    "USMALLINT",
    "UINTEGER",
    "UBIGINT",
    "UHUGEINT",
    "FLOAT",
    "DOUBLE",
    "DECIMAL",
];

/// A table or a view to measure: its name as a subject, as a query reads
/// it, and its columns with whether their values add up.
struct Measured {
    name: String,
    from: String,
    columns: Vec<(String, bool)>,
}

/// The measures of every table and view outside the ledger's schema that
/// is no check: its rows, and per column the empty values, the distinct
/// values and, where the values add up, their sum. One read per object;
/// an object that cannot be read has no measures.
fn measure(conn: &Connection, checks: &[String]) -> Vec<(String, &'static str, Option<String>)> {
    let columns = text_rows(
        conn,
        &format!(
            "SELECT schema_name, table_name, column_name, data_type FROM duckdb_columns() \
             WHERE database_name = '{LAKE}' AND schema_name <> '{LEDGER}' \
             ORDER BY schema_name, table_name, column_index"
        ),
        &[],
    )
    .unwrap_or_default();
    let mut objects: Vec<Measured> = Vec::new();
    for row in columns {
        let [Some(schema), Some(table), Some(column), Some(kind)] = row.as_slice() else {
            continue;
        };
        let name = format!("{schema}.{table}");
        if checks.contains(&name) {
            continue;
        }
        let adds_up = NUMERIC.iter().any(|n| kind.starts_with(n));
        match objects.last_mut() {
            Some(last) if last.name == name => last.columns.push((column.clone(), adds_up)),
            _ => objects.push(Measured {
                name,
                from: format!("{LAKE}.{}.{}", quote_name(schema), quote_name(table)),
                columns: vec![(column.clone(), adds_up)],
            }),
        }
    }
    let mut measured = Vec::new();
    for Measured {
        name,
        from,
        columns,
    } in objects
    {
        let mut select = vec!["count(*)::DOUBLE".to_string()];
        let mut named = vec![(name.clone(), "row_count")];
        for (column, adds_up) in &columns {
            let quoted = quote_name(column);
            let subject = format!("{name}.{column}");
            select.push(format!("(count(*) - count({quoted}))::DOUBLE"));
            named.push((subject.clone(), "null_values"));
            select.push(format!("count(DISTINCT {quoted})::DOUBLE"));
            named.push((subject.clone(), "distinct_values"));
            if *adds_up {
                select.push(format!("sum({quoted})::DOUBLE"));
                named.push((subject, "sum"));
            }
        }
        let sql = format!("SELECT {} FROM {from}", select.join(", "));
        match text_rows(conn, &sql, &[]) {
            Ok(rows) => {
                if let Some(row) = rows.into_iter().next() {
                    measured.extend(named.into_iter().zip(row).map(|((s, m), v)| (s, m, v)));
                }
            }
            Err(e) => tracing::warn!(object = %name, error = %e, "not measured"),
        }
    }
    measured
}

/// What a write left behind, looked at and stored in one snapshot of its
/// own: every check with its count, and every measure. Answers the
/// checks and the measures that differ from the write before.
fn observe(conn: &Connection, snapshot: Option<i64>) -> (Vec<Check>, Vec<Moved>) {
    let listed = check_views(conn);
    let views: Vec<String> = listed
        .iter()
        .filter_map(|row| match row.as_slice() {
            [Some(schema), Some(view), _] => Some(format!("{schema}.{view}")),
            _ => None,
        })
        .collect();
    let measured = measure(conn, &views);
    if listed.is_empty() && measured.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let at = snapshot.map_or("NULL".to_string(), |s| s.to_string());
    let stored = (|| -> Result<(Vec<Check>, Vec<Moved>), LakeError> {
        run(conn, "BEGIN")?;
        // the measures first: a check may read them
        if !measured.is_empty() {
            let values: Vec<String> = measured
                .iter()
                .map(|(subject, measure, value)| {
                    format!(
                        "({}, '{measure}', {at}, {}, now())",
                        quote_text(subject),
                        value
                            .as_deref()
                            .map_or("NULL".to_string(), |v| format!("{}::DOUBLE", quote_text(v))),
                    )
                })
                .collect();
            run(
                conn,
                &format!(
                    "INSERT INTO {LAKE}.{LEDGER}.measurement VALUES {}",
                    values.join(", ")
                ),
            )?;
        }
        let checks = count_checks(conn, listed);
        for (check, from, rule) in &checks {
            let sample = match check.broken_rows {
                Some(n) if n > 0 => text_rows(
                    conn,
                    &format!(
                        "SELECT to_json(list(t))::VARCHAR FROM (SELECT * FROM {from} LIMIT 5) t"
                    ),
                    &[],
                )
                .ok()
                .and_then(|r| r.first().and_then(|c| c.first().cloned().flatten())),
                _ => None,
            };
            let sql = format!(
                "INSERT INTO {LAKE}.{LEDGER}.check_result VALUES ($view, {}, {at}, {}, {}, {}, now())",
                rule.as_deref().map_or("NULL".to_string(), quote_text),
                check
                    .broken_rows
                    .map_or("NULL".to_string(), |n| n.to_string()),
                sample.as_deref().map_or("NULL".to_string(), quote_text),
                check
                    .error
                    .as_deref()
                    .map_or("NULL".to_string(), quote_text),
            );
            rows(conn, &sql, &[("view", &check.view)])?;
        }
        let moved = text_rows(
            conn,
            &format!(
                "SELECT subject, measure, before::VARCHAR, value::VARCHAR FROM {LAKE}.{LEDGER}.drift \
                 WHERE snapshot_id = {at} ORDER BY subject, measure"
            ),
            &[],
        )?
        .into_iter()
        .filter_map(|row| match row.as_slice() {
            [Some(subject), Some(measure), before, now] => Some(Moved {
                subject: subject.clone(),
                measure: measure.clone(),
                before: before.as_deref().and_then(|v| v.parse().ok()),
                now: now.as_deref().and_then(|v| v.parse().ok()),
            }),
            _ => None,
        })
        .collect();
        run(
            conn,
            &format!(
                "CALL {LAKE}.set_commit_message('glossdb', {})",
                quote_text(&format!("the checks and measures after snapshot {at}"))
            ),
        )?;
        run(conn, "COMMIT")?;
        Ok((
            checks.into_iter().map(|(check, _, _)| check).collect(),
            moved,
        ))
    })();
    stored.unwrap_or_else(|e| {
        let _ = run(conn, "ROLLBACK");
        tracing::warn!(error = %e, "the checks and measures were not stored");
        (Vec::new(), Vec::new())
    })
}

/// One statement, run: a read answers rows under the cap, anything else
/// answers what it did.
fn execute_one(conn: &Connection, statement: &str, cap: usize) -> Result<Outcome, LakeError> {
    let (schema, batches) = rows(conn, statement, &[])?;
    if is_read(statement) {
        let (batches, truncated) = cut(batches, cap);
        return Ok(Outcome::Rows {
            schema,
            batches,
            truncated,
        });
    }
    let head: String = words(statement)
        .into_iter()
        .take(3)
        .collect::<Vec<_>>()
        .join(" ");
    // a write answers a count where the engine gives one
    let count = rows_as_text(&batches)
        .first()
        .filter(|r| r.len() == 1)
        .and_then(|r| r[0].clone());
    Ok(Outcome::Done(match count {
        Some(n) if n.parse::<u64>().is_ok() => format!("{head}: {n} rows"),
        _ => head,
    }))
}

/// The instance with the lake attached. A lake that does not hold the
/// ledger gets it, and from then on refuses a commit without a message.
fn open(config: &Config) -> Result<(Environment, Instance), LakeError> {
    let environment = Environment::new()?;
    let mut builder = InstanceBuilder::new();
    if let Some(dir) = &config.extension_dir {
        builder = builder.option("extension_directory", dir.display().to_string());
    }
    let instance = builder.build(&environment)?;
    instance.attach(AttachBuilder::new(StorageLocation::InMemory).make_default())?;
    let conn = instance.connect()?;
    let spill = std::env::temp_dir().join("glossdb");
    run(
        &conn,
        &format!(
            "SET temp_directory = {}",
            quote_text(&spill.display().to_string())
        ),
    )?;
    if let Some(mb) = config.memory_limit_mb {
        run(&conn, &format!("SET memory_limit = '{mb}MB'"))?;
    }
    run(&conn, "INSTALL ducklake")?;
    run(&conn, "LOAD ducklake")?;
    let catalog = if config.catalog.starts_with("ducklake:") {
        config.catalog.clone()
    } else {
        format!("ducklake:{}", config.catalog)
    };
    run(
        &conn,
        &format!(
            "ATTACH {} AS {LAKE} (DATA_PATH {}, OVERRIDE_DATA_PATH true)",
            quote_text(&catalog),
            quote_text(&format!("{}/", config.warehouse.trim_end_matches('/')))
        ),
    )?;
    run(&conn, &format!("USE {LAKE}"))?;
    let has_ledger = !text_rows(
        &conn,
        &format!(
            "SELECT 1 FROM duckdb_schemas() WHERE database_name = '{LAKE}' AND schema_name = '{LEDGER}'"
        ),
        &[],
    )?
    .is_empty();
    if !has_ledger {
        run(&conn, "BEGIN")?;
        for sql in LEDGER_SQL {
            run(&conn, sql)?;
        }
        run(
            &conn,
            &format!("CALL {LAKE}.set_commit_message('glossdb', 'the ledger')"),
        )?;
        run(&conn, "COMMIT")?;
        run(
            &conn,
            &format!("CALL {LAKE}.set_option('require_commit_message', true)"),
        )?;
    }
    drop(conn);
    Ok((environment, instance))
}

impl Plane {
    /// Open the lake.
    pub async fn open(config: Config) -> Result<Plane, LakeError> {
        let (environment, instance) = tokio::task::spawn_blocking({
            let config = config.clone();
            move || open(&config)
        })
        .await
        .map_err(LakeError::engine)??;
        Ok(Plane {
            _environment: environment,
            instance: Arc::new(instance),
            config,
        })
    }

    pub fn row_cap(&self) -> usize {
        self.config.row_cap
    }

    /// The lake's schemas beside its own and the ledger's.
    pub async fn schemas(&self) -> Result<Vec<String>, LakeError> {
        let instance = Arc::clone(&self.instance);
        tokio::task::spawn_blocking(move || {
            let conn = instance.connect()?;
            let found = text_rows(
                &conn,
                &format!(
                    "SELECT schema_name FROM duckdb_schemas() WHERE database_name = '{LAKE}' \
                     AND schema_name NOT IN ('main', '{LEDGER}') ORDER BY 1"
                ),
                &[],
            )?;
            Ok(found
                .into_iter()
                .filter_map(|r| r.into_iter().next().flatten())
                .collect())
        })
        .await
        .map_err(LakeError::engine)?
    }

    /// One call: its statements in one transaction, as `actor`, opened on
    /// `schema` where one is named. A call that writes carries `reason`.
    pub async fn call(
        &self,
        actor: Actor,
        schema: Option<&str>,
        statements: &str,
        reason: Option<&str>,
    ) -> Result<Called, LakeError> {
        let instance = Arc::clone(&self.instance);
        let schema = schema.map(str::to_string);
        let statements = statements.to_string();
        let reason = reason
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_string);
        let cap = self.config.row_cap;
        tokio::task::spawn_blocking(move || {
            let conn = instance.connect()?;
            match &schema {
                Some(schema) => run(&conn, &format!("USE {LAKE}.{}", quote_name(schema)))
                    .map_err(|_| LakeError::UnknownSchema(schema.clone()))?,
                None => run(&conn, &format!("USE {LAKE}"))?,
            }
            call(&conn, &actor, &statements, reason.as_deref(), cap)
        })
        .await
        .map_err(LakeError::engine)?
    }
}

/// The call, on its connection.
fn call(
    conn: &Connection,
    actor: &Actor,
    statements: &str,
    reason: Option<&str>,
    cap: usize,
) -> Result<Called, LakeError> {
    let pieces = split_statements(statements);
    let total = pieces.len();
    let at = |index: usize, source: LakeError| {
        if total == 1 {
            source
        } else {
            LakeError::Statement {
                index: index + 1,
                total,
                source: Box::new(source),
            }
        }
    };
    for (i, piece) in pieces.iter().enumerate() {
        if let Some(why) = closed(piece) {
            return Err(at(i, refused("closed", why)));
        }
        if actor.kind == ActorKind::Agent
            && !is_read(piece)
            && let Some(why) = kept(piece)
        {
            return Err(at(i, refused("kept_table", why)));
        }
    }
    let run_all = || -> Result<Vec<Outcome>, LakeError> {
        pieces
            .iter()
            .enumerate()
            .map(|(i, piece)| execute_one(conn, piece, cap).map_err(|e| at(i, e)))
            .collect()
    };
    if pieces.iter().all(|p| is_read(p) || is_use(p)) {
        return Ok(Called {
            outcomes: run_all()?,
            snapshot: None,
            stated: 0,
            carried_over: 0,
            checks: Vec::new(),
            moved: Vec::new(),
        });
    }
    let Some(reason) = reason else {
        return Err(refused(
            "no_reason",
            "this call changes the lake and carries no reason. Send it again with `reason`: one \
             sentence on why, as a person reading the history would need it. Nothing was stored."
                .to_string(),
        ));
    };
    let before = comments(conn)?;
    let made = objects(conn)?;
    let seen = newest_snapshot(conn);
    run(conn, "BEGIN")?;
    let ran = (|| -> Result<(Vec<Outcome>, usize, usize), LakeError> {
        let outcomes = run_all()?;
        let carried = carry_over(conn, &before, &made)?;
        stamp(conn, actor, seen)?;
        declared_once(conn)?;
        let changed = changes(conn, actor, &before, &comments(conn)?)?;
        record(conn, actor, reason, &changed)?;
        run(
            conn,
            &format!(
                "CALL {LAKE}.set_commit_message({}, {})",
                quote_text(&actor.author()),
                quote_text(reason)
            ),
        )?;
        run(conn, "COMMIT")?;
        Ok((outcomes, changed.len(), carried))
    })();
    let (outcomes, stated, carried_over) = match ran {
        Ok(done) => done,
        Err(e) => {
            let _ = run(conn, "ROLLBACK");
            return Err(e);
        }
    };
    let snapshot = newest_snapshot(conn);
    let (checks, moved) = observe(conn, snapshot);
    Ok(Called {
        outcomes,
        snapshot,
        stated,
        carried_over,
        checks,
        moved,
    })
}
