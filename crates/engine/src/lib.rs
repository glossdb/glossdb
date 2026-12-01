//! DuckDB and the lake as they ship, with nothing of ours loaded into
//! them. This crate knows connections, transactions and snapshots; it
//! knows nothing of facts, checks or measures.
//!
//! - **One writer.** Every write goes through a bounded queue to one
//!   thread that owns the writing connection, so writes run one after
//!   the other. A write that finds the queue full is refused at once
//!   ([`EngineError::Busy`]).
//! - **A write is one transaction and at most one snapshot**, committed
//!   with its author and message.
//! - **Readers beside it.** A read runs on a connection of its own.
//! - **Another process may write the lake too.** A commit that conflicts
//!   with it is rolled back and the write run again, a bounded number of
//!   times. Writes that keep conflicting open a circuit breaker, and
//!   further writes are refused until it closes.

#![warn(clippy::unwrap_used)]

mod session;

use std::path::Path;
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use duckdb_neo::environment::{Environment, StorageLocation};
use duckdb_neo::instance::{AttachBuilder, Instance, InstanceBuilder};
use tokio::sync::{Semaphore, oneshot};

pub use arrow;
pub use session::{Parsed, Piece, Rows, Session, quote_name, quote_text, rows_as_text};

/// The lake's name in the engine.
pub const LAKE: &str = "lake";

/// Why the engine did not do what it was asked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EngineError {
    /// DuckDB's or the lake's own refusal, in its words.
    #[error("{0}")]
    Refused(String),
    /// As [`EngineError::Refused`], by a transaction that could not
    /// commit beside another one.
    #[error("{0}")]
    Conflict(String),
    #[error("the lake is busy: too many writes are waiting. Send the call again.")]
    Busy,
    #[error(
        "writes are paused: the last ones kept conflicting with another writer of this lake. \
         Send the call again in a moment."
    )]
    Paused,
    #[error("the engine has stopped")]
    Stopped,
}

impl From<duckdb_neo::Error> for EngineError {
    fn from(e: duckdb_neo::Error) -> Self {
        match e.code {
            duckdb_neo::error::DuckDBError::DatabaseTransaction => EngineError::Conflict(e.message),
            _ => EngineError::Refused(e.message),
        }
    }
}

impl From<arrow::error::ArrowError> for EngineError {
    fn from(e: arrow::error::ArrowError) -> Self {
        EngineError::Refused(e.to_string())
    }
}

/// Where the lake is, and how much the engine takes on.
#[derive(Debug, Clone)]
pub struct Config {
    /// The lake's catalog: a path to a `.ducklake` file, or a
    /// `ducklake:` URI.
    pub catalog: String,
    /// The lake's data path.
    pub warehouse: String,
    /// Where DuckDB's own extensions are installed; none, its default.
    pub extension_dir: Option<std::path::PathBuf>,
    pub memory_limit_mb: Option<u64>,
    /// Writes that may wait behind the one that runs.
    pub waiting_writes: usize,
    /// Reads that may run at once.
    pub readers: usize,
    /// Times a write is run again after a conflict.
    pub retries: u32,
    /// Writes in a row that may give up on conflicts before writes are
    /// paused, and for how long.
    pub pause_after: u32,
    pub pause: Duration,
}

impl Config {
    /// One directory that holds the catalog and the lake's files.
    pub fn directory(workspace: &Path) -> Config {
        Config {
            catalog: workspace.join("catalog.ducklake").display().to_string(),
            warehouse: workspace.join("warehouse").display().to_string(),
            extension_dir: None,
            memory_limit_mb: None,
            waiting_writes: 64,
            readers: 8,
            retries: 3,
            pause_after: 3,
            pause: Duration::from_secs(10),
        }
    }
}

/// Who commits, and why: what the lake's snapshot records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub author: String,
    pub message: String,
}

/// One write. The engine opens a transaction, runs it, and commits.
pub trait Write: Send + 'static {
    type Output: Send + 'static;
    type Error: From<EngineError> + Send + 'static;

    /// Inside the transaction. `Ok(None)` commits nothing: the
    /// transaction is rolled back. After a conflict it runs again from
    /// the start, in a new transaction, so it keeps nothing from a run
    /// before.
    fn run(&mut self, session: &Session) -> Result<Option<Commit>, Self::Error>;

    /// Whether to run again after `run` gave this error: the write has
    /// learned something from the run that failed and would do
    /// otherwise. A statement that fails while it runs ends the
    /// transaction, so what follows it needs a new one.
    fn again(&mut self, _error: &Self::Error) -> bool {
        false
    }

    /// After the transaction, before the next write: `snapshot` is the
    /// one this write committed, none where it committed nothing.
    fn finish(self, session: &Session, snapshot: Option<i64>) -> Self::Output;
}

type Job = Box<dyn FnOnce(&Session, &Limits) + Send>;

/// How often a write is tried, and the breaker that pauses writes.
struct Limits {
    retries: u32,
    pause_after: u32,
    pause: Duration,
    state: Mutex<(u32, Option<Instant>)>,
}

impl Limits {
    fn paused(&self) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        match state.1 {
            Some(until) if Instant::now() < until => true,
            Some(_) => {
                *state = (0, None);
                false
            }
            None => false,
        }
    }

    fn committed(&self) {
        if let Ok(mut state) = self.state.lock() {
            *state = (0, None);
        }
    }

    fn gave_up(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.0 += 1;
            if state.0 >= self.pause_after {
                state.1 = Some(Instant::now() + self.pause);
            }
        }
    }
}

/// The database and the environment it lives in. Every connection
/// holds one of these, so the environment outlasts the last connection:
/// the fields drop in the order written, the database first.
struct Database {
    instance: Instance,
    _environment: Environment,
}

/// The engine: the lake, its writer and its readers.
pub struct Engine {
    database: Arc<Database>,
    /// The queue to the writer; none once the engine is closing.
    writer: Option<SyncSender<Job>>,
    writing: Option<std::thread::JoinHandle<()>>,
    readers: Arc<Semaphore>,
    limits: Arc<Limits>,
}

impl Drop for Engine {
    /// Close the queue and wait for the writer: it finishes the writes
    /// it has taken on, and gives its connection back before the
    /// database goes.
    fn drop(&mut self) {
        self.writer = None;
        if let Some(writing) = self.writing.take() {
            let _ = writing.join();
        }
    }
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine").finish_non_exhaustive()
    }
}

fn open(config: &Config) -> Result<Database, EngineError> {
    let environment = Environment::new()?;
    let mut builder = InstanceBuilder::new();
    if let Some(dir) = &config.extension_dir {
        builder = builder.option("extension_directory", dir.display().to_string());
    }
    let instance = builder.build(&environment)?;
    instance.attach(AttachBuilder::new(StorageLocation::InMemory).make_default())?;
    let session = Session::on(&instance)?;
    let spill = std::env::temp_dir().join("glossdb");
    session.run(&format!(
        "SET temp_directory = {}",
        quote_text(&spill.display().to_string())
    ))?;
    if let Some(mb) = config.memory_limit_mb {
        session.run(&format!("SET memory_limit = '{mb}MB'"))?;
    }
    session.run("INSTALL ducklake")?;
    session.run("LOAD ducklake")?;
    // The time zone extension is loaded here and not on demand: loaded
    // while a statement that needs it is being bound for its plan
    // (`current_date` under a function), the engine answers with a wrong
    // error or ends the process.
    session.run("INSTALL icu")?;
    session.run("LOAD icu")?;
    let catalog = if config.catalog.starts_with("ducklake:") {
        config.catalog.clone()
    } else {
        format!("ducklake:{}", config.catalog)
    };
    session.run(&format!(
        "ATTACH {} AS {LAKE} (DATA_PATH {}, OVERRIDE_DATA_PATH true)",
        quote_text(&catalog),
        quote_text(&format!("{}/", config.warehouse.trim_end_matches('/')))
    ))?;
    // the lake refuses a commit that does not say who and why
    let required = session.texts(
        &format!("SELECT value FROM {LAKE}.options() WHERE option_name = 'require_commit_message'"),
        &[],
    )?;
    if required
        .first()
        .and_then(|r| r.first().cloned().flatten())
        .as_deref()
        != Some("true")
    {
        session.run(&format!(
            "CALL {LAKE}.set_option('require_commit_message', true)"
        ))?;
    }
    drop(session);
    Ok(Database {
        instance,
        _environment: environment,
    })
}

/// The stack of the thread that writes and of each thread that reads.
const STACK: usize = 512 * 1024 * 1024;

/// How often a write may ask to run again after a run that failed.
const AGAIN: u32 = 16;

/// One write on the writing connection: its transaction, the commit, and
/// the same again after a conflict.
fn write<W: Write>(mut job: W, session: &Session, limits: &Limits) -> Result<W::Output, W::Error> {
    let mut last = EngineError::Stopped;
    let mut tries = 0;
    let mut learned = 0;
    while tries <= limits.retries {
        session.run("BEGIN")?;
        let commit = match job.run(session) {
            Ok(Some(commit)) => commit,
            Ok(None) => {
                session.run("ROLLBACK")?;
                return Ok(job.finish(session, None));
            }
            Err(e) => {
                let _ = session.run("ROLLBACK");
                if learned < AGAIN && job.again(&e) {
                    learned += 1;
                    continue;
                }
                return Err(e);
            }
        };
        let before = session.snapshot()?;
        let committed = session
            .run(&format!(
                "CALL {LAKE}.set_commit_message({}, {})",
                quote_text(&commit.author),
                quote_text(&commit.message)
            ))
            .and_then(|()| session.run("COMMIT"));
        match committed {
            Ok(()) => {
                limits.committed();
                let after = session.snapshot()?;
                return Ok(job.finish(session, after.filter(|a| Some(*a) != before)));
            }
            Err(conflict @ EngineError::Conflict(_)) => {
                let _ = session.run("ROLLBACK");
                last = conflict;
                tries += 1;
            }
            Err(other) => {
                let _ = session.run("ROLLBACK");
                return Err(other.into());
            }
        }
    }
    limits.gave_up();
    Err(last.into())
}

impl Engine {
    /// Open the lake and start its writer.
    pub async fn open(config: Config) -> Result<Engine, EngineError> {
        let database = tokio::task::spawn_blocking({
            let config = config.clone();
            move || open(&config)
        })
        .await
        .map_err(|_| EngineError::Stopped)??;
        let database = Arc::new(database);
        let limits = Arc::new(Limits {
            retries: config.retries,
            pause_after: config.pause_after.max(1),
            pause: config.pause,
            state: Mutex::new((0, None)),
        });
        let (writer, jobs) = sync_channel::<Job>(config.waiting_writes);
        let (ready, started) = std::sync::mpsc::channel();
        let writing = std::thread::Builder::new()
            .name("glossdb-writer".into())
            // the engine binds a deep query by recursion, and so is its
            // plan read; the memory is taken as it is used
            .stack_size(STACK)
            .spawn({
                let database = Arc::clone(&database);
                let limits = Arc::clone(&limits);
                move || {
                    let session = match Session::on(&database.instance)
                        .and_then(|s| s.run(&format!("USE {LAKE}")).map(|()| s))
                    {
                        Ok(session) => {
                            let _ = ready.send(Ok(()));
                            session
                        }
                        Err(e) => {
                            let _ = ready.send(Err(e));
                            return;
                        }
                    };
                    for job in jobs {
                        job(&session, &limits);
                    }
                    // the connection goes before the database it is on
                    drop(session);
                    drop(database);
                }
            })
            .map_err(|e| EngineError::Refused(e.to_string()))?;
        started.recv().map_err(|_| EngineError::Stopped)??;
        Ok(Engine {
            database,
            writer: Some(writer),
            writing: Some(writing),
            readers: Arc::new(Semaphore::new(config.readers.max(1))),
            limits,
        })
    }

    /// Run one write: queued behind the writes before it, in one
    /// transaction. Refused at once where the queue is full or writes
    /// are paused.
    pub async fn write<W: Write>(&self, job: W) -> Result<W::Output, W::Error> {
        if self.limits.paused() {
            return Err(EngineError::Paused.into());
        }
        let (done, result) = oneshot::channel();
        let queued: Job = Box::new(move |session, limits| {
            let _ = done.send(write(job, session, limits));
        });
        let Some(writer) = &self.writer else {
            return Err(EngineError::Stopped.into());
        };
        match writer.try_send(queued) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => return Err(EngineError::Busy.into()),
            Err(TrySendError::Disconnected(_)) => return Err(EngineError::Stopped.into()),
        }
        result.await.map_err(|_| EngineError::Stopped)?
    }

    /// Run one read on a connection of its own, beside the writer.
    pub async fn read<R, E, F>(&self, read: F) -> Result<R, E>
    where
        R: Send + 'static,
        E: From<EngineError> + Send + 'static,
        F: FnOnce(&Session) -> Result<R, E> + Send + 'static,
    {
        let permit = Arc::clone(&self.readers)
            .acquire_owned()
            .await
            .map_err(|_| EngineError::Stopped)?;
        let database = Arc::clone(&self.database);
        // a thread of its own, with the stack the writer has: a read
        // binds the same deep queries
        let (done, result) = oneshot::channel();
        std::thread::Builder::new()
            .name("glossdb-reader".into())
            .stack_size(STACK)
            .spawn(move || {
                let _permit = permit;
                let read = Session::on(&database.instance)
                    .and_then(|session| session.run(&format!("USE {LAKE}")).map(|()| session))
                    .map_err(E::from)
                    .and_then(|session| {
                        let read = read(&session);
                        drop(session);
                        read
                    });
                let _ = done.send(read);
            })
            .map_err(|e| EngineError::Refused(e.to_string()))?;
        result.await.map_err(|_| EngineError::Stopped)?
    }
}
