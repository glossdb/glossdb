//! DuckDB and the lake as they ship, with nothing of ours loaded into
//! them. This crate knows connections, transactions and snapshots; it
//! knows nothing of facts, checks or measures.
//!
//! - **A connection per call**, made on one of the runtime's blocking
//!   threads and closed when the call ends, so nothing of a call (an
//!   open transaction, a temporary table) outlives it.
//! - **One write at a time.** A write waits its turn; one that finds too
//!   many waiting is refused at once ([`EngineError::Busy`]).
//! - **A write is one transaction and at most one snapshot**, committed
//!   with its author and message.
//! - **Reads beside it**, many at once.
//! - **A call ends.** One that runs past the deadline is interrupted,
//!   and so is a read whose caller has gone. A write does not depend on
//!   its caller: it runs to its end.
//! - **Another process may write the lake too.** A commit that conflicts
//!   with it is rolled back and the write run again, a bounded number of
//!   times. Writes that keep conflicting open a circuit breaker, and
//!   further writes are refused until it closes.

#![warn(clippy::unwrap_used)]

mod session;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use duckdb_neo::connection::InterruptHandle;
use duckdb_neo::environment::{Environment, StorageLocation};
use duckdb_neo::instance::{AttachBuilder, Instance, InstanceBuilder};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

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
    #[error("the call ran longer than the server lets a call run, and was stopped")]
    Deadline,
    /// The commit went through and what followed it did not.
    #[error(
        "the write is stored, but the server could not read back what it stored ({0}). \
         Do not send it again: read the lake to see it."
    )]
    Stored(String),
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
    /// How long a call may run before it is interrupted.
    pub deadline: Duration,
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
            readers: 64,
            deadline: Duration::from_secs(600),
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

/// Why a call was asked to stop.
const DEADLINE: u8 = 1;
const GONE: u8 = 2;

/// The stop of one call: asked from outside its thread. A statement
/// that runs is interrupted; the next one is not started.
#[derive(Default)]
pub(crate) struct Stop {
    why: AtomicU8,
    running: Mutex<Option<InterruptHandle>>,
}

impl Stop {
    fn arm(&self, handle: InterruptHandle) {
        if let Ok(mut running) = self.running.lock() {
            *running = Some(handle);
        }
    }

    fn ask(&self, why: u8) {
        self.why.store(why, Ordering::SeqCst);
        if let Ok(running) = self.running.lock()
            && let Some(handle) = running.as_ref()
        {
            let _ = handle.interrupt();
        }
    }

    /// The refusal of a call that was asked to stop; none while it may
    /// go on.
    pub(crate) fn asked(&self) -> Option<EngineError> {
        match self.why.load(Ordering::SeqCst) {
            0 => None,
            DEADLINE => Some(EngineError::Deadline),
            _ => Some(EngineError::Stopped),
        }
    }
}

/// Asks a read to stop when its caller goes before it has answered.
struct Caller(Option<Arc<Stop>>);

impl Drop for Caller {
    fn drop(&mut self) {
        if let Some(stop) = self.0.take() {
            stop.ask(GONE);
        }
    }
}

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

/// The engine: the lake and the calls that run on it.
pub struct Engine {
    database: Arc<Database>,
    /// The one write that runs.
    writing: Arc<Semaphore>,
    /// The write that runs and those that wait behind it.
    taken_on: Arc<Semaphore>,
    readers: Arc<Semaphore>,
    reads_at_once: u32,
    limits: Arc<Limits>,
    deadline: Duration,
    closing: AtomicBool,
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
    let session = Session::on(&instance, Arc::default())?;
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

/// How often a write may ask to run again after a run that failed.
const AGAIN: u32 = 16;

/// One write on its connection: its transaction, the commit, and the
/// same again after a conflict.
fn write<W: Write>(mut job: W, session: &Session, limits: &Limits) -> Result<W::Output, W::Error> {
    let mut last = EngineError::Stopped;
    let mut tries = 0;
    let mut learned = 0;
    while tries <= limits.retries {
        session.run("BEGIN")?;
        let commit = match job.run(session) {
            Ok(Some(commit)) => commit,
            Ok(None) => {
                let _ = session.run("ROLLBACK");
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
                // from here the write is stored whatever follows
                let after = session
                    .snapshot()
                    .map_err(|e| EngineError::Stored(e.to_string()))?;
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
    /// Open the lake.
    pub async fn open(config: Config) -> Result<Engine, EngineError> {
        let database = tokio::task::spawn_blocking({
            let config = config.clone();
            move || open(&config)
        })
        .await
        .map_err(|_| EngineError::Stopped)??;
        let reads_at_once = u32::try_from(config.readers.max(1)).unwrap_or(u32::MAX);
        Ok(Engine {
            database: Arc::new(database),
            writing: Arc::new(Semaphore::new(1)),
            taken_on: Arc::new(Semaphore::new(config.waiting_writes + 1)),
            readers: Arc::new(Semaphore::new(reads_at_once as usize)),
            reads_at_once,
            limits: Arc::new(Limits {
                retries: config.retries,
                pause_after: config.pause_after.max(1),
                pause: config.pause,
                state: Mutex::new((0, None)),
            }),
            deadline: config.deadline,
            closing: AtomicBool::new(false),
        })
    }

    /// Run `work` on a connection of its own, on a blocking thread, and
    /// interrupt it at the deadline. `held` is given back when the
    /// connection is closed. With `caller`, the work is interrupted
    /// when the caller goes before the answer.
    async fn on_connection<T, F, H>(&self, held: H, caller: bool, work: F) -> Result<T, EngineError>
    where
        T: Send + 'static,
        F: FnOnce(&Session) -> T + Send + 'static,
        H: Send + 'static,
    {
        let stop = Arc::new(Stop::default());
        let database = Arc::clone(&self.database);
        let mut running = tokio::task::spawn_blocking({
            let stop = Arc::clone(&stop);
            move || {
                let _held = held;
                let session = Session::on(&database.instance, stop)?;
                session.run(&format!("USE {LAKE}"))?;
                let done = work(&session);
                // the connection goes before the database it is on
                drop(session);
                drop(database);
                Ok::<T, EngineError>(done)
            }
        });
        let deadline = self.deadline;
        // watched from a task of its own, so the deadline holds for a
        // call whose caller has gone
        let watched = tokio::spawn({
            let stop = Arc::clone(&stop);
            async move {
                match tokio::time::timeout(deadline, &mut running).await {
                    Ok(done) => done,
                    Err(_) => {
                        stop.ask(DEADLINE);
                        running.await
                    }
                }
            }
        });
        let mut gone = Caller(caller.then_some(stop));
        let done = watched.await;
        gone.0 = None;
        match done {
            Ok(Ok(done)) => done,
            // the work panicked: its connection is closed, what it held
            // is given back, and the next call runs
            Ok(Err(e)) | Err(e) => Err(EngineError::Refused(format!(
                "the call failed inside the server: {e}"
            ))),
        }
    }

    /// Run one write: behind the writes before it, in one transaction.
    /// Refused at once where too many wait or writes are paused.
    pub async fn write<W: Write>(&self, job: W) -> Result<W::Output, W::Error> {
        if self.closing.load(Ordering::SeqCst) {
            return Err(EngineError::Stopped.into());
        }
        if self.limits.paused() {
            return Err(EngineError::Paused.into());
        }
        let taken_on = Arc::clone(&self.taken_on)
            .try_acquire_owned()
            .map_err(|_| EngineError::Busy)?;
        let turn: OwnedSemaphorePermit = Arc::clone(&self.writing)
            .acquire_owned()
            .await
            .map_err(|_| EngineError::Stopped)?;
        let limits = Arc::clone(&self.limits);
        self.on_connection((turn, taken_on), false, move |session| {
            write(job, session, &limits)
        })
        .await?
    }

    /// Run one read on a connection of its own, beside the writes.
    pub async fn read<R, E, F>(&self, read: F) -> Result<R, E>
    where
        R: Send + 'static,
        E: From<EngineError> + Send + 'static,
        F: FnOnce(&Session) -> Result<R, E> + Send + 'static,
    {
        if self.closing.load(Ordering::SeqCst) {
            return Err(EngineError::Stopped.into());
        }
        let permit = Arc::clone(&self.readers)
            .acquire_owned()
            .await
            .map_err(|_| EngineError::Stopped)?;
        self.on_connection(permit, true, read).await?
    }

    /// Whether the engine answers a read.
    pub async fn answers(&self) -> bool {
        self.read(|session| session.run("SELECT 1")).await.is_ok()
    }

    /// Take on no further call and wait for those that run. Each ends
    /// by itself or at its deadline.
    pub async fn close(&self) {
        self.closing.store(true, Ordering::SeqCst);
        let _ = self.readers.acquire_many(self.reads_at_once).await;
        let _ = self.writing.acquire().await;
    }
}
