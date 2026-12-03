use duckdb_neo::connection::Connection;
use duckdb_neo::enums::LogicalTypeID;
use duckdb_neo::instance::Instance;
use duckdb_neo::query_result::StatementType;
use duckdb_neo::value::Value;
use duckdb_neo::vector::Unknown;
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

/// One value of a read, by the engine's type. A number too large or
/// too exact for the variants, and a value of any other type (a date,
/// a time, an interval, a UUID), is the text the engine writes for it.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    List(Vec<Cell>),
    /// A struct: its fields by name, in order.
    Fields(Vec<(String, Cell)>),
    /// A map: its keys and values, in order.
    Pairs(Vec<(Cell, Cell)>),
}

/// A read's columns, each with its type as the engine writes it, and
/// its rows. `truncated` says that the read had more rows than were
/// asked for; the rest was not read.
#[derive(Debug, Clone, PartialEq)]
pub struct Rows {
    pub columns: Vec<(String, String)>,
    pub rows: Vec<Vec<Cell>>,
    pub truncated: bool,
}

impl Cell {
    /// The cell as a text, NULL as `None`: a number as Rust writes it, a
    /// nested value as JSON.
    pub fn text(&self) -> Option<String> {
        match self {
            Cell::Null => None,
            Cell::Bool(is) => Some(is.to_string()),
            Cell::Int(number) => Some(number.to_string()),
            Cell::Float(number) => Some(format!("{number:?}")),
            Cell::Text(text) => Some(text.clone()),
            nested => Some(nested.json()),
        }
    }

    fn json(&self) -> String {
        let quoted = |text: &str| format!("{text:?}");
        let list = |cells: &[Cell]| cells.iter().map(Cell::json).collect::<Vec<_>>().join(",");
        match self {
            Cell::Null => "null".into(),
            Cell::Text(text) => quoted(text),
            Cell::List(cells) => format!("[{}]", list(cells)),
            Cell::Fields(fields) => {
                let fields: Vec<String> = fields
                    .iter()
                    .map(|(name, cell)| format!("{}:{}", quoted(name), cell.json()))
                    .collect();
                format!("{{{}}}", fields.join(","))
            }
            Cell::Pairs(pairs) => {
                let pairs: Vec<String> = pairs
                    .iter()
                    .map(|(key, value)| format!("[{},{}]", key.json(), value.json()))
                    .collect();
                format!("[{}]", pairs.join(","))
            }
            scalar => scalar.text().unwrap_or_default(),
        }
    }
}

impl Rows {
    /// Every cell as a text.
    pub fn texts(&self) -> Vec<Vec<Option<String>>> {
        self.rows
            .iter()
            .map(|row| row.iter().map(Cell::text).collect())
            .collect()
    }
}

type Texts = Vec<Vec<Option<String>>>;

fn cell(value: &Value) -> Result<Cell, EngineError> {
    use LogicalTypeID as T;
    if value.is_null()? {
        return Ok(Cell::Null);
    }
    let kind = value.logical_type()?;
    let written = || -> Result<String, EngineError> { Ok(value.dbg_string()?) };
    Ok(match kind.id()? {
        T::Boolean => Cell::Bool(written()? == "true"),
        T::TinyInt
        | T::SmallInt
        | T::Integer
        | T::BigInt
        | T::UTinyInt
        | T::USmallInt
        | T::UInteger
        | T::UBigInt
        | T::HugeInt
        | T::UHugeInt => {
            let text = written()?;
            text.parse().map_or(Cell::Text(text), Cell::Int)
        }
        T::Float | T::Double | T::Decimal => {
            let text = written()?;
            match text.parse::<f64>() {
                Ok(number) if number.is_finite() => Cell::Float(number),
                _ => Cell::Text(text),
            }
        }
        T::List | T::Array => Cell::List(
            value
                .children()?
                .iter()
                .map(cell)
                .collect::<Result<_, _>>()?,
        ),
        T::Struct => {
            let names = kind.get_params()?;
            let fields = value.children()?;
            Cell::Fields(
                names
                    .into_iter()
                    .zip(&fields)
                    .map(|((name, _), field)| Ok((name, cell(field)?)))
                    .collect::<Result<_, EngineError>>()?,
            )
        }
        // the engine hands a map out as its keys and values in turn
        T::Map => Cell::Pairs(
            value
                .children()?
                .chunks(2)
                .map(|pair| match pair {
                    [key, value] => Ok((cell(key)?, cell(value)?)),
                    _ => Err(EngineError::Refused(
                        "the engine returned a map with a key and no value".into(),
                    )),
                })
                .collect::<Result<_, EngineError>>()?,
        ),
        _ => Cell::Text(written()?),
    })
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

    /// A statement's columns and rows, at most `cap` rows of them. The
    /// rows are read as they come: past the cap the read is ended.
    pub fn rows(&self, sql: &str, cap: usize) -> Result<Rows, EngineError> {
        self.may_go_on()?;
        self.stopped((|| {
            let mut result = self.conn.query(sql, Parameters::None)?;
            let mut rows = Vec::new();
            let mut columns = None;
            let mut truncated = false;
            'chunks: while let Some(chunk) = result.next_chunk()? {
                if columns.is_none() {
                    columns = Some(result.schema()?.get_all()?);
                }
                let width = columns.as_ref().map_or(0, Vec::len);
                let vectors = (0..width)
                    .map(|i| chunk.get_vector_at::<Unknown>(i))
                    .collect::<Result<Vec<_>, _>>()?;
                for row in 0..chunk.row_count()? {
                    if rows.len() == cap {
                        truncated = true;
                        break 'chunks;
                    }
                    rows.push(
                        vectors
                            .iter()
                            .map(|v| cell(&v.get_value_slow(row)?))
                            .collect::<Result<Vec<_>, _>>()?,
                    );
                }
            }
            let columns = match columns {
                Some(columns) => columns,
                None => result.schema()?.get_all()?,
            };
            Ok(Rows {
                columns: columns
                    .iter()
                    .map(|(name, kind)| Ok((name.clone(), kind.to_text()?)))
                    .collect::<Result<_, EngineError>>()?,
                rows,
                truncated,
            })
        })())
    }

    /// A statement's rows, every cell as the text the engine writes for
    /// it and NULL as `None`, with `$name` parameters bound as text.
    pub fn texts(&self, sql: &str, params: &[(&str, &str)]) -> Result<Texts, EngineError> {
        self.may_go_on()?;
        self.stopped(self.read(sql, params))
    }

    fn read(&self, sql: &str, params: &[(&str, &str)]) -> Result<Texts, EngineError> {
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
        let mut result = self.conn.query(sql, parameters)?;
        let mut rows = Texts::new();
        while let Some(chunk) = result.next_chunk()? {
            let width = result.schema()?.len()?;
            let height = chunk.row_count()?;
            let from = rows.len();
            rows.resize(from + height, Vec::with_capacity(width));
            for column in 0..width {
                let vector = chunk.get_vector_at::<Unknown>(column)?;
                for (row, into) in rows[from..].iter_mut().enumerate() {
                    let value = vector.get_value_slow(row)?;
                    into.push(if value.is_null()? {
                        None
                    } else {
                        Some(value.dbg_string()?)
                    });
                }
            }
        }
        Ok(rows)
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
