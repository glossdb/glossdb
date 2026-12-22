//! The process: one DuckDB instance on the lake, a connection per call on
//! tokio's blocking pool, one write at a time beside N reads, each with a bounded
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
use serde::ser::{Error as _, Serialize, Serializer};
use serde_json::value::{RawValue, to_raw_value};
use serde_json::{Map, Value};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

mod error;
pub mod start;

pub use duckdb_neo::query_result::StatementType;
pub use error::{Code, Error};
use start::text;
pub use tokio_util::sync::CancellationToken as Caller;

pub type Row = Map<String, Value>;
pub type Params<'a> = &'a [&'a dyn QueryParameter];

/// A check at a snapshot of the lake: what a compiled function is asked for ([`Session::function`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Asked {
    pub schema_name: String,
    pub check_name: String,
    pub snapshot_id: i64,
}

/// What a check found at a snapshot: the number of its rows, or the engine's error.
#[derive(Clone, Debug, duckdb_neo::AsDuckDB)]
#[duckdb(writer)]
pub struct Found {
    pub rows_found: Option<i64>,
    pub error: Option<String>,
}

/// One connection, for one call.
pub struct Session {
    base: Arc<Base>,
    conn: Connection,
    stop: CancellationToken,
    /// Of a connection that works for a compiled function: where it and each connection beside it can be
    /// interrupted, because the engine does not stop them with the statement that called the function.
    watched: Option<Watched>,
}

type Watched = Arc<std::sync::Mutex<Vec<InterruptHandle>>>;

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

/// A row of a result as a JSON object by column name.
struct Cells<'a>(&'a [String], Vec<duckdb_neo::value::Value>);

impl Serialize for Cells<'_> {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_map(self.0.iter().zip(self.1.iter().map(Cell)))
    }
}

/// One engine value as JSON, by the engine's type. JSON is passed on as it stands. What JSON has no type for is the
/// engine's text.
struct Cell<'a>(&'a duckdb_neo::value::Value);

impl Serialize for Cell<'_> {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        let v = self.0;
        let no = |e: duckdb_neo::Error| S::Error::custom(e.message);
        if v.is_null().map_err(no)? {
            return to.serialize_none();
        }
        let kind = v.logical_type().map_err(no)?;
        let text = || v.dbg_string().map_err(no);
        match kind.id().map_err(no)? {
            T::Boolean => v.get::<bool>().map_err(no)?.serialize(to),
            T::BigInt => v.get::<i64>().map_err(no)?.serialize(to),
            T::Integer => v.get::<i32>().map_err(no)?.serialize(to),
            // a number that is none (nan, inf) is the engine's text: JSON has no number for it
            T::Double => match v.get::<f64>().map_err(no)?.filter(|n| n.is_finite()) {
                Some(number) => number.serialize(to),
                None => text()?.serialize(to),
            },
            T::Varchar if kind.name().map_err(no)? == "JSON" => {
                let stored = v.get::<String>().map_err(no)?.unwrap_or_default();
                // the engine also takes NaN, Infinity and a comma at the end: such a value is its text
                match serde_json::from_str::<&RawValue>(&stored) {
                    Ok(json) => json.serialize(to),
                    Err(_) => stored.serialize(to),
                }
            }
            T::Varchar => v.get::<String>().map_err(no)?.serialize(to),
            T::List | T::Array => to.collect_seq(v.children().map_err(no)?.iter().map(Cell)),
            T::Struct => {
                let names = kind.get_params().map_err(no)?;
                let names: Vec<String> = names.into_iter().map(|(name, _)| name).collect();
                Cells(&names, v.children().map_err(no)?).serialize(to)
            }
            // the other numbers: a JSON number where it holds the value, as a sum over whole numbers does
            id @ (T::TinyInt
            | T::SmallInt
            | T::HugeInt
            | T::UTinyInt
            | T::USmallInt
            | T::UInteger
            | T::UBigInt
            | T::UHugeInt
            | T::Float) => {
                let text = text()?;
                let whole = matches!(id, T::HugeInt | T::UHugeInt);
                if let Ok(number) = text.parse::<i64>() {
                    number.serialize(to)
                } else if let Ok(number) = text.parse::<u64>() {
                    number.serialize(to)
                } else {
                    match text.parse::<f64>().ok().filter(|n| !whole && n.is_finite()) {
                        Some(number) => number.serialize(to),
                        None => text.serialize(to),
                    }
                }
            }
            // a decimal too, digit for digit: a float would change the figure
            _ => text()?.serialize(to),
        }
    }
}

/// A value the engine gave and JSON could not be written from.
fn unwritten(e: serde_json::Error) -> Error {
    Error::new(Code::Internal, e.to_string())
}

impl Session {
    /// A connection beside this one, with transactions of its own. It starts nothing more once this call is stopped.
    pub fn beside(&self) -> Result<Session, Error> {
        let conn = self.base.instance.connect()?;
        if let Some(watched) = &self.watched {
            watched
                .lock()
                .map_err(|_| Error::new(Code::Internal, "A stopped call left a lock.".to_string()))?
                .push(conn.interrupt_handle());
        }
        Ok(Session {
            conn,
            base: Arc::clone(&self.base),
            stop: self.stop.clone(),
            watched: self.watched.clone(),
        })
    }

    /// Compiles a function into the engine, for what SQL cannot do: SQL calls `name(schema, check, snapshot_id)`
    /// and gets what `work` found for each row of a batch. `work` gets the rows of the batch and a way to a
    /// connection of its own: the statement that called the function still runs on its connection. The engine
    /// cannot stop that work with the statement, so it is stopped `deadline` after the function was called.
    pub fn function(
        &self,
        name: &str,
        deadline: Duration,
        work: impl Fn(&dyn Fn() -> Result<Session, Error>, &[Asked]) -> Result<Vec<Found>, Error>
        + Send
        + Sync
        + 'static,
    ) -> Result<(), Error> {
        use duckdb_neo::DuckDBType;
        use duckdb_neo::scalar::MicroScalar;
        use duckdb_neo::signature::{FunctionParameter, SignatureBuilder};
        use duckdb_neo::vector::RowWriter;
        // the instance holds the function: a strong reference to the instance from it would keep both for ever
        let base = Arc::downgrade(&self.base);
        let signature = SignatureBuilder::new()
            .param(FunctionParameter::new::<String>("schema_name"))
            .param(FunctionParameter::new::<String>("check_name"))
            .param(FunctionParameter::new::<i64>("snapshot_id"))
            .return_type(Found::logical_type(&self.conn)?);
        let function =
            move |_: &duckdb_neo::connection::Context,
                  input: &mut duckdb_neo::data_chunk::VectorCollection,
                  mut output: duckdb_neo::vector::Vector<'_, Found>| {
                let asked: Vec<Asked> = {
                    let schemas = input.get_vector_at::<String>(0)?;
                    let checks = input.get_vector_at::<String>(1)?;
                    let snapshots = input.get_vector_at::<i64>(2)?;
                    (schemas.row_reader()?.iter())
                        .zip(checks.row_reader()?.iter())
                        .zip(snapshots.row_reader()?.iter())
                        .map(|((schema, check), snapshot)| Asked {
                            schema_name: schema.unwrap_or_default().to_string(),
                            check_name: check.unwrap_or_default().to_string(),
                            snapshot_id: snapshot.copied().unwrap_or_default(),
                        })
                        .collect()
                };
                let stop = CancellationToken::new();
                let watched = Watched::default();
                let beside = || {
                    let base = base.upgrade().ok_or_else(|| {
                        Error::new(Code::Internal, "The lake is closed.".to_string())
                    })?;
                    let first = Session {
                        conn: base.instance.connect()?,
                        base,
                        stop: stop.clone(),
                        watched: Some(Arc::clone(&watched)),
                    };
                    // registered like the connections beside it
                    first.beside()
                };
                let found = std::thread::scope(|scope| {
                    let (done, wait) = std::sync::mpsc::channel::<()>();
                    let (stop, watched) = (&stop, &watched);
                    scope.spawn(move || {
                        if wait
                            .recv_timeout(deadline)
                            .is_err_and(|e| e == std::sync::mpsc::RecvTimeoutError::Timeout)
                        {
                            stop.cancel();
                            for running in watched.lock().iter().flat_map(|w| w.iter()) {
                                let _ = running.interrupt();
                            }
                        }
                    });
                    let found = work(&beside, &asked);
                    drop(done);
                    found
                })
                // not as an internal error: the engine takes one as fatal and closes the database
                .map_err(|e| duckdb_neo::Error::invalid_input(e.message))?;
                output.set_size(asked.len())?;
                let mut writer = output.row_writer()?;
                for (row, found) in found.iter().enumerate() {
                    writer.set(row, found)?;
                }
                Ok(())
            };
        MicroScalar::with_signature(name, signature, function).register(&self.conn)?;
        Ok(())
    }

    fn query(
        &self,
        sql: &str,
        params: Params,
    ) -> Result<duckdb_neo::query_result::QueryResult<'_>, Error> {
        // an interrupt reaches a running statement only: between two statements the token says stop
        if self.stop.is_cancelled() {
            return Err(Error::new(Code::Busy, "The call was cancelled."));
        }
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
        let mut rows = Vec::new();
        self.each_row(sql, params, |row| {
            if let Value::Object(row) = serde_json::to_value(row).map_err(unwritten)? {
                rows.push(row);
            }
            Ok(())
        })?;
        Ok(rows)
    }

    /// As `rows`, each as the text that is sent. `room`: the characters there are for it, and what is left after.
    /// It stops at the first row that does not fit. `whole`: the room of a call, of which earlier statements may have
    /// taken a part: the error then says so, because the result may fit in a call of its own.
    pub fn texts(
        &self,
        sql: &str,
        room: &mut usize,
        whole: usize,
    ) -> Result<Vec<Box<RawValue>>, Error> {
        let why = if *room < whole {
            TOO_BIG_TOGETHER
        } else {
            TOO_BIG
        };
        let mut rows = Vec::new();
        self.each_row(sql, &[], |row| {
            let text = to_raw_value(&row).map_err(unwritten)?;
            // with the comma after it
            let size = text.get().chars().count() + 1;
            *room = room
                .checked_sub(size)
                .ok_or_else(|| Error::new(Code::Statement, why))?;
            rows.push(text);
            Ok(())
        })?;
        Ok(rows)
    }

    fn each_row(
        &self,
        sql: &str,
        params: Params,
        mut take: impl FnMut(Cells) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut result = self.query(sql, params)?;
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
                let cells = columns.iter().map(|c| c.get_value_slow(row));
                take(Cells(&names, cells.collect::<Result<_, _>>()?))?;
            }
        }
        Ok(())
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
                    format!("A query of the server returned a row in an unexpected format: {e}"),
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
                "A query of the server that must return exactly one row returned none or several.",
            )),
        }
    }
}

const TOO_BIG_TOGETHER: &str = "The results of the statements of this call are too large to return together. No result of the call is returned. Send this statement in a call of its own.";
const TOO_BIG: &str = "The result is too large to return. Paginate with ORDER BY, LIMIT and OFFSET, or reduce the result: filter, aggregate, select fewer columns, or shorten a long text with substr().";

/// How much the process takes on.
#[derive(Clone, Copy)]
pub struct Limits {
    /// Connections to the engine at once, reading or writing. The engine itself keeps their work apart.
    pub connections: usize,
    /// How long a call waits for a connection before it is answered `busy`.
    pub wait: Duration,
    pub deadline: Duration,
    /// The characters of all rows a reading call sends to its caller. A bigger result is an error.
    pub answer_chars: usize,
}

/// What the server keeps in the lake for itself: a schema, and what fills it once, in a new lake, in one
/// transaction. The schema's name is the server's, not a caller's value.
pub struct Own<'a> {
    pub schema: &'a str,
    pub fill: &'a dyn Fn(&Session) -> Result<(), Error>,
    /// Run each time the lake is opened: what the server keeps in memory beside the lake.
    pub memory: &'a dyn Fn(&Session) -> Result<(), Error>,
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
    writer: Arc<Semaphore>,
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

impl Db {
    /// Open the lake; a new lake gets the server's own schema. `init`: the statements the engine starts with, run
    /// once; they attach the lake `AS lake` ([`start`]).
    pub fn open(init: &str, limits: Limits, own: &Own) -> Result<Db, Error> {
        let env = Environment::new()?;
        let instance = InstanceBuilder::new().build(&env)?;
        instance.attach(AttachBuilder::new(StorageLocation::InMemory).make_default())?;
        let base = Arc::new(Base {
            instance,
            _env: env,
        });
        let session = Session {
            conn: base.instance.connect()?,
            base: Arc::clone(&base),
            stop: CancellationToken::new(),
            watched: None,
        };
        session.script(init)?;
        session.run("USE lake", &[])?;
        (own.memory)(&session)?;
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
                "CALL lake.set_commit_message('glossdb', 'Create the schema of the server in a new lake')",
                &[],
            )?;
            session.run("COMMIT", &[])?;
        }
        (own.ready)(&session)?;
        drop(session);
        Ok(Db {
            base,
            connections: Arc::new(Semaphore::new(limits.connections)),
            limits,
            shutdown: CancellationToken::new(),
            tasks: TaskTracker::new(),
            writer: Arc::new(Semaphore::new(1)),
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

    /// A connection of the pool, or `busy` when none came free within the wait. Nothing ran. A write also takes the
    /// one write permit first: a write reads the snapshots before and after its own commit, and no other write may
    /// commit between them.
    async fn turn(
        &self,
        write: bool,
    ) -> Result<(Option<OwnedSemaphorePermit>, OwnedSemaphorePermit), Error> {
        let admit = async {
            let writer = if write {
                Some(self.writer.clone().acquire_owned().await?)
            } else {
                None
            };
            let slot = self.connections.clone().acquire_owned().await?;
            Ok::<_, tokio::sync::AcquireError>((writer, slot))
        };
        match tokio::time::timeout(self.limits.wait, admit).await {
            Ok(Ok(permits)) if !self.shutdown.is_cancelled() => Ok(permits),
            Ok(_) => Err(Error::new(Code::Busy, "The server is shutting down.")),
            Err(_) => Err(Error::new(
                Code::Busy,
                "No connection became available within the wait time. Send the call again.",
            )),
        }
    }

    /// The one place a call meets the engine, and the one place it is ended.
    async fn run<R, F>(
        &self,
        permit: (Option<OwnedSemaphorePermit>, OwnedSemaphorePermit),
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
            base: Arc::clone(&self.base),
            conn,
            stop: stop.0.clone(),
            watched: None,
        };
        // the permit is held as long as the connection works, whoever waits for it
        let mut job = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            session.run("USE lake", &[])?;
            work(&session)
        });
        let (code, why) = tokio::select! {
            done = &mut job => return done.map_err(|e| Error::new(Code::Internal, format!("The call failed with an internal error: {e}")))?,
            () = tokio::time::sleep(self.limits.deadline) => (Code::Deadline, "The call exceeded its deadline and was cancelled."),
            () = caller.cancelled() => (Code::Gone, "The caller disconnected."),
            () = self.shutdown.cancelled() => (Code::Busy, "The server is shutting down."),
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
        let permit = self.turn(false).await?;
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
        let permit = self.turn(true).await?;
        let db = self.clone();
        let task = self
            .tasks
            .spawn(async move { db.run(permit, CancellationToken::new(), work).await });
        task.await
            .map_err(|e| Error::new(Code::Internal, e.to_string()))?
    }

    /// Take on no further call, stop those that run, and wait for them.
    pub async fn close(&self) {
        self.shutdown.cancel();
        self.writer.close();
        self.connections.close();
        self.tasks.close();
        self.tasks.wait().await;
    }
}
