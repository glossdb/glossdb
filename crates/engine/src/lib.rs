//! The process: one DuckDB instance on the lake, a connection per call on
//! tokio's blocking pool, one write permit and N read permits with a bounded
//! wait, and one place that ends a call (deadline, caller gone, shutdown).
//! Reads are typed: a row becomes a struct by column name, or an error.

use std::sync::Arc;
use std::time::Duration;

use duckdb_neo::connection::{Connection, InterruptHandle};
use duckdb_neo::enums::LogicalTypeID as T;
use duckdb_neo::environment::{Environment, StorageLocation};
use duckdb_neo::instance::{AttachBuilder, Instance, InstanceBuilder};
use duckdb_neo::vector::Unknown;
use duckdb_neo::{Parameters, QueryParameter};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

mod error;
mod function;
pub use function::{Row as FunctionRow, TextFunction};

pub use duckdb_neo::QueryParameter as Parameter;
pub use duckdb_neo::query_result::StatementType;
pub use error::{Code, Error};
pub use tokio_util::sync::CancellationToken as Caller;

pub type Row = Map<String, Value>;
pub type Params<'a> = &'a [&'a dyn QueryParameter];

/// One connection, for one call.
pub struct Session {
    conn: Connection,
    stop: CancellationToken,
    /// The statements this connection ran.
    pub statements: std::cell::Cell<u32>,
}

/// A result's column names, each once, as the engine itself names them where a query is read as a table: a name
/// the result has again gets behind it how many came before (`k`, `k_1`, `K_2`), so that a row keeps every column.
/// A name is the same in any case, as it is to the engine.
fn distinct(names: Vec<String>) -> Vec<String> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut taken = std::collections::HashSet::new();
    names
        .into_iter()
        .map(|name| {
            let before = seen.entry(name.to_lowercase()).or_insert(0);
            let mut given = match *before {
                0 => name,
                n => format!("{name}_{n}"),
            };
            *before += 1;
            // a name made this way that the result already has moves on
            while !taken.insert(given.to_lowercase()) {
                given.push('_');
            }
            given
        })
        .collect()
}

/// One engine value as JSON, by the engine's type. What JSON has no type for is the engine's text.
fn json(v: &duckdb_neo::value::Value) -> Result<Value, Error> {
    if v.is_null()? {
        return Ok(Value::Null);
    }
    let kind = v.logical_type()?;
    let missing = || Error::new(Code::Internal, "the engine returned no value");
    Ok(match kind.id()? {
        T::Boolean => Value::Bool(v.get::<bool>()?.ok_or_else(missing)?),
        T::BigInt => Value::from(v.get::<i64>()?.ok_or_else(missing)?),
        T::Integer => Value::from(v.get::<i32>()?.ok_or_else(missing)?),
        // a number that is none (nan, inf) is the engine's text: JSON has no number for it
        T::Double => {
            let number = v.get::<f64>()?.ok_or_else(missing)?;
            match serde_json::Number::from_f64(number) {
                Some(number) => Value::Number(number),
                None => Value::String(v.dbg_string()?),
            }
        }
        // a decimal is the engine's text, digit for digit: a float would change the figure
        T::Decimal => Value::String(v.dbg_string()?),
        T::Varchar => Value::String(v.get::<String>()?.ok_or_else(missing)?),
        T::List | T::Array => {
            Value::Array(v.children()?.iter().map(json).collect::<Result<_, _>>()?)
        }
        T::Struct => {
            let fields = kind.get_params()?.into_iter().zip(v.children()?);
            Value::Object(
                fields
                    .map(|((name, _), field)| Ok((name, json(&field)?)))
                    .collect::<Result<_, Error>>()?,
            )
        }
        // the other numbers: a JSON number where it holds the value, as a sum over whole numbers does
        T::TinyInt
        | T::SmallInt
        | T::HugeInt
        | T::UTinyInt
        | T::USmallInt
        | T::UInteger
        | T::UBigInt
        | T::UHugeInt
        | T::Float => {
            let text = v.dbg_string()?;
            let number = text
                .parse::<i64>()
                .map(Value::from)
                .or_else(|_| text.parse::<u64>().map(Value::from))
                .ok()
                .or_else(|| {
                    let whole = matches!(kind.id(), Ok(T::HugeInt | T::UHugeInt));
                    text.parse::<f64>()
                        .ok()
                        .filter(|_| !whole)
                        .and_then(|f| serde_json::Number::from_f64(f).map(Value::Number))
                });
            number.unwrap_or(Value::String(text))
        }
        _ => Value::String(v.dbg_string()?),
    })
}

impl Session {
    fn query(
        &self,
        sql: &str,
        params: Params,
    ) -> Result<duckdb_neo::query_result::QueryResult<'_>, Error> {
        // an interrupt reaches a running statement only: between two statements the token says stop
        if self.stop.is_cancelled() {
            return Err(Error::new(Code::Busy, "the call was stopped"));
        }
        self.statements.set(self.statements.get() + 1);
        let params = if params.is_empty() {
            Parameters::None
        } else {
            Parameters::positional(params)
        };
        Ok(self.conn.query(sql, params)?)
    }

    /// A value of the call, bound into a variable of the connection: the steps read it with `getvariable`.
    pub fn set(&self, name: &'static str, value: &dyn QueryParameter) -> Result<(), Error> {
        self.run(&format!("SET VARIABLE {name} = $1"), &[value])
            .map(|_| ())
    }

    /// Run a statement for its effect: the rows it changed.
    pub fn run(&self, sql: &str, params: Params) -> Result<usize, Error> {
        Ok(self.query(sql, params)?.drain()?)
    }

    /// Each statement of a file, in order.
    pub fn script(&self, file: &str) -> Result<(), Error> {
        for statement in self.conn.parse_inspect(file)? {
            self.run(statement?.get_text()?, &[])?;
        }
        Ok(())
    }

    /// A statement's rows, each a JSON object by column name.
    pub fn rows(&self, sql: &str, params: Params) -> Result<Vec<Row>, Error> {
        let mut all = usize::MAX;
        Ok(self.rows_within(sql, params, usize::MAX, &mut all)?.0)
    }

    /// A statement's rows up to `most` rows and `room` characters of JSON; `room` is what is left of it after.
    /// True: there were more rows. They are not fetched.
    pub fn rows_within(
        &self,
        sql: &str,
        params: Params,
        most: usize,
        room: &mut usize,
    ) -> Result<(Vec<Row>, bool), Error> {
        let mut result = self.query(sql, params)?;
        let mut rows = Vec::new();
        while let Some(chunk) = result.next_chunk()? {
            let names: Vec<String> = result
                .schema()?
                .get_all()?
                .into_iter()
                .map(|(name, _)| name)
                .collect();
            let names = distinct(names);
            let columns = (0..names.len())
                .map(|i| chunk.get_vector_at::<Unknown>(i))
                .collect::<Result<Vec<_>, _>>()?;
            for row in 0..chunk.row_count()? {
                let cells = names.iter().zip(&columns);
                let row = cells
                    .map(|(n, c)| Ok((n.clone(), json(&c.get_value_slow(row)?)?)))
                    .collect::<Result<Row, Error>>()?;
                if most < usize::MAX || *room < usize::MAX {
                    let size = serde_json::to_string(&row).map_or(0, |s| s.len());
                    if rows.len() >= most || size > *room {
                        return Ok((rows, true));
                    }
                    *room -= size;
                }
                rows.push(row);
            }
        }
        Ok((rows, false))
    }

    /// The one typed read: every row into `T` by column name. A row that does not fit is an error.
    pub fn read<R: DeserializeOwned>(&self, sql: &str, params: Params) -> Result<Vec<R>, Error> {
        let fit = |row| serde_json::from_value(Value::Object(row));
        self.rows(sql, params)?
            .into_iter()
            .map(fit)
            .collect::<Result<_, _>>()
            .map_err(|e| {
                Error::new(
                    Code::Internal,
                    format!("a row of a read does not fit what the server expects: {e}"),
                )
            })
    }

    /// As `read`, for exactly one row.
    pub fn one<R: DeserializeOwned>(&self, sql: &str, params: Params) -> Result<R, Error> {
        let mut rows = self.read(sql, params)?;
        match (rows.pop(), rows.is_empty()) {
            (Some(row), true) => Ok(row),
            _ => Err(Error::new(
                Code::Internal,
                "a read that returns one row returned none or several",
            )),
        }
    }
}

/// How much the process takes on.
#[derive(Clone, Copy)]
pub struct Limits {
    /// Connections to the engine at once, reading or writing. The engine itself keeps their work apart.
    pub connections: usize,
    /// How long a call waits for a connection before it is answered `busy`.
    pub wait: Duration,
    pub deadline: Duration,
    /// The most a reading call answers to its caller: rows of one statement, and characters of all its rows
    /// as JSON. What is beyond is not fetched, and the answer says so.
    pub answer_rows: usize,
    pub answer_chars: usize,
}

/// What the server keeps in the lake for itself: a schema, and what fills it once, in a new lake, in one
/// transaction; and the functions it adds to the engine. The schema's name is the server's, not a caller's value.
pub struct Own<'a> {
    pub schema: &'a str,
    pub fill: &'a dyn Fn(&Session) -> Result<(), Error>,
    /// The server's own functions inside the engine, registered each time the lake is opened.
    pub functions: &'a [TextFunction],
    /// Run each time the lake is opened: what the server keeps in memory beside the lake.
    pub memory: &'a str,
    /// Run last each time the lake is opened, the own schema being there: fills what is kept in memory.
    pub ready: &'a dyn Fn(&Session) -> Result<(), Error>,
}

/// The instance drops before the environment: field order.
struct Base {
    instance: Instance,
    _env: Environment,
}

#[derive(Clone)]
pub struct Db {
    base: Arc<Base>,
    connections: Arc<Semaphore>,
    pub limits: Limits,
    pub shutdown: CancellationToken,
    tasks: TaskTracker,
    /// Told after every commit of this process: what wakes the loop that brings contracts up to date.
    pub committed: Arc<Notify>,
}

/// Stops a call from outside its thread: no further statement starts, a running one is interrupted.
/// Dropped with the call's future, so a caller that goes stops its read.
struct Stop(CancellationToken, InterruptHandle);
impl Drop for Stop {
    fn drop(&mut self) {
        self.0.cancel();
        let _ = self.1.interrupt();
    }
}

fn text(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// The statements that attach a lake under the name the server uses. `catalog`: a `.ducklake` file or
/// `postgres:…`, as DuckLake takes it; `data_path`: where the lake's files are.
pub fn attach(catalog: &str, data_path: &str) -> String {
    format!(
        "LOAD ducklake; ATTACH {} AS lake (DATA_PATH {});",
        text(&format!("ducklake:{catalog}")),
        text(data_path)
    )
}

/// The start text with the process's environment in reach of its statements: each variable of the
/// environment is a DuckDB variable while the text runs (`getvariable('<NAME>')` in a `CREATE SECRET` or
/// an `ATTACH`) and is gone after it. This is how a deployment's secrets and places arrive.
pub fn with_environment(init: &str, environment: impl Iterator<Item = (String, String)>) -> String {
    let named: Vec<(String, String)> = environment
        .filter(|(name, _)| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
        .collect();
    let mut out = String::new();
    for (name, value) in &named {
        out.push_str(&format!("SET VARIABLE \"{name}\" = {};\n", text(value)));
    }
    out.push_str(init);
    out.push_str("\n;\n");
    for (name, _) in &named {
        out.push_str(&format!("RESET VARIABLE \"{name}\";\n"));
    }
    out
}

impl Db {
    /// Open the lake; a new lake gets the server's own schema. `init`: the statements the engine starts
    /// with, in its own language, run once: where the extensions are, what it loads, the deployment's secrets,
    /// the lake attached `AS lake` ([`attach`] writes that statement for a catalog and a place of files), and
    /// what the engine may reach after. A view that uses an extension loaded there binds from the first call
    /// and after every start.
    pub fn open(init: &str, limits: Limits, own: &Own) -> Result<Db, Error> {
        let env = Environment::new()?;
        let instance = InstanceBuilder::new().build(&env)?;
        instance.attach(AttachBuilder::new(StorageLocation::InMemory).make_default())?;
        let session = Session {
            conn: instance.connect()?,
            stop: CancellationToken::new(),
            statements: std::cell::Cell::new(0),
        };
        session.script(init)?;
        session.run("USE lake", &[])?;
        for function in own.functions {
            function::register(&session.conn, function)?;
        }
        session.script(own.memory)?;
        // the files fill the schema in one transaction: a schema without a table is a start that stopped before it
        let there = session.rows(
            "SELECT 1 FROM duckdb_tables() WHERE database_name = 'lake' AND schema_name = $1 LIMIT 1",
            &[&own.schema],
        )?;
        if there.is_empty() {
            // a setting of a schema is taken once the schema is committed
            session.run(&format!("CREATE SCHEMA IF NOT EXISTS {}", own.schema), &[])?;
            session.run(
                &format!(
                    "CALL lake.set_option('data_inlining_row_limit', 1000, schema => {})",
                    text(own.schema)
                ),
                &[],
            )?;
            session.run("BEGIN", &[])?;
            (own.fill)(&session)?;
            session.run(
                "CALL lake.set_commit_message('glossdb', 'a new lake gets the server''s own schema')",
                &[],
            )?;
            session.run("COMMIT", &[])?;
        }
        (own.ready)(&session)?;
        drop(session);
        Ok(Db {
            base: Arc::new(Base {
                instance,
                _env: env,
            }),
            connections: Arc::new(Semaphore::new(limits.connections)),
            limits,
            shutdown: CancellationToken::new(),
            tasks: TaskTracker::new(),
            committed: Arc::new(Notify::new()),
        })
    }

    /// The statements of a text as the engine's parser splits them. Nothing runs.
    pub fn pieces(&self, sql: &str) -> Result<Vec<(String, StatementType)>, Error> {
        let conn = self.base.instance.connect()?;
        let pieces = conn.parse_inspect(sql)?.map(|s| {
            let s = s?;
            Ok((s.get_text()?.to_string(), s.get_type()?))
        });
        pieces.collect()
    }

    /// A connection of the pool, or `busy` when none came free within the wait. Nothing ran.
    async fn turn(&self) -> Result<OwnedSemaphorePermit, Error> {
        if self.shutdown.is_cancelled() {
            return Err(Error::new(Code::Busy, "the server is stopping"));
        }
        match tokio::time::timeout(
            self.limits.wait,
            Arc::clone(&self.connections).acquire_owned(),
        )
        .await
        {
            Ok(Ok(permit)) => Ok(permit),
            Ok(Err(_)) => Err(Error::new(Code::Busy, "the server is stopping")),
            Err(_) => Err(Error::new(
                Code::Busy,
                "no connection is free: send the call again",
            )),
        }
    }

    /// The one place a call meets the engine, and the one place it is ended.
    async fn run<R, F>(
        &self,
        permit: OwnedSemaphorePermit,
        caller: CancellationToken,
        work: F,
    ) -> Result<R, Error>
    where
        R: Send + 'static,
        F: FnOnce(&Session) -> Result<R, Error> + Send + 'static,
    {
        let conn = self.base.instance.connect()?;
        let stop = Stop(CancellationToken::new(), conn.interrupt_handle());
        let session = Session {
            conn,
            stop: stop.0.clone(),
            statements: std::cell::Cell::new(0),
        };
        // the permit is held as long as the connection works, whoever waits for it
        let mut job = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            session.run("USE lake", &[])?;
            work(&session)
        });
        let (code, why) = tokio::select! {
            done = &mut job => return done.map_err(|e| Error::new(Code::Internal, format!("the call failed inside the server: {e}")))?,
            () = tokio::time::sleep(self.limits.deadline) => (Code::Deadline, "the call ran past its deadline and was stopped"),
            () = caller.cancelled() => (Code::Gone, "the caller went"),
            () = self.shutdown.cancelled() => (Code::Busy, "the server is stopping"),
        };
        drop(stop);
        // a commit that was faster than the stop is still the call's answer
        match job.await {
            Ok(Ok(done)) => Ok(done),
            _ => Err(Error::new(code, why)),
        }
    }

    /// A read beside the writes. It ends when its caller goes.
    pub async fn read<R, F>(&self, caller: CancellationToken, work: F) -> Result<R, Error>
    where
        R: Send + 'static,
        F: FnOnce(&Session) -> Result<R, Error> + Send + 'static,
    {
        let permit = self.turn().await?;
        self.tasks
            .track_future(self.run(permit, caller, work))
            .await
    }

    /// A write. A task of its own: it runs to its end without its caller.
    pub async fn write<R, F>(&self, work: F) -> Result<R, Error>
    where
        R: Send + 'static,
        F: FnOnce(&Session) -> Result<R, Error> + Send + 'static,
    {
        let permit = self.turn().await?;
        let db = self.clone();
        let task = self
            .tasks
            .spawn(async move { db.run(permit, CancellationToken::new(), work).await });
        let done = task
            .await
            .map_err(|e| Error::new(Code::Internal, e.to_string()))?;
        self.committed.notify_one();
        done
    }

    /// Take on no further call, stop those that run, and wait for them.
    pub async fn close(&self) {
        self.shutdown.cancel();
        self.tasks.close();
        self.tasks.wait().await;
    }
}
