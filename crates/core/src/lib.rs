//! The core: a call that writes with who and why, or reads; the server's work after a writing call; the
//! answer. The SQL is in `sql/`; this puts the files in order and says what an error means.

#![warn(clippy::unwrap_used)]

use serde::Deserialize;

use glossdb_engine::{Code, Db, Error, Limits, Own, Row, Session};

macro_rules! sql {
    ($file:literal) => {
        include_str!(concat!("../sql/", $file, ".sql"))
    };
}

/// The schema the server keeps in the lake for itself.
pub const OWN: &str = "gloss";

/// Open the lake. A new lake gets the server's own tables, views and macros.
pub fn open(catalog: &str, data_path: &str, limits: Limits) -> Result<Db, Error> {
    let files = [sql!("ledger"), sql!("views"), sql!("reads")];
    Db::open(
        catalog,
        data_path,
        limits,
        &Own {
            schema: OWN,
            files: &files,
        },
    )
}

/// One statement of a caller, and whether the engine's parser calls it a transaction statement.
pub struct Statement {
    pub text: String,
    pub transaction: bool,
}
fn statements_of(db: &Db, text: &str) -> Result<Vec<Statement>, Error> {
    let pieces = db.pieces(text)?.into_iter();
    Ok(pieces
        .map(|(text, kind)| Statement {
            text,
            transaction: kind == glossdb_engine::StatementType::Transaction,
        })
        .collect())
}

pub struct Call {
    pub actor: String,
    pub reason: String,
    pub id: String,
    /// The caller's statements, as the engine's parser split them.
    pub statements: Vec<Statement>,
}

#[derive(Debug)]
pub struct Answer {
    /// The snapshot the call committed. None: the call changed nothing.
    pub snapshot_id: Option<i64>,
    /// Each statement that changed rows, by its number from 1, with the rows the engine says it changed.
    pub rows_changed: Vec<Row>,
    /// The state, computed now and not stored, of what this call touched.
    pub state_after_call: State,
    /// What the server could not do after the call: a load the engine stopped, a row view it refused.
    pub failed_after_call: Vec<Row>,
    pub passes: u32,
    /// Milliseconds: the caller's transaction, and the loop after it.
    pub ms: (f64, f64),
}
#[derive(Debug, Default)]
pub struct State {
    /// Each table of a source the call asked a load for: the rows that came, went and changed (DuckLake's change
    /// feed), the columns of the changed rows, and the read that sets what came against what stood.
    pub load_changed: Vec<Row>,
    /// Each table and output the call touched, a load's tables among them: its rows now and how many filters
    /// are stated on it, or the engine's error when it cannot be read to the end.
    pub tables: Vec<Row>,
    /// Each check the call created, replaced or whose tables it touched: the rows it finds, or the engine's error.
    pub checks: Vec<Row>,
    /// Per table the call touched and stated filter: the rows that break it.
    pub filters_broken: Vec<Row>,
    /// A fact on what the call touched whose property or value the property list does not know.
    pub facts_not_understood: Vec<Row>,
    /// Every view above what the call touched that the engine no longer accepts.
    pub views_broken: Vec<Row>,
}

#[derive(Deserialize)]
struct Snapshot {
    snapshot: Option<i64>,
}
#[derive(Deserialize)]
struct Base {
    base: i64,
}

/// What the process remembers between calls: the snapshot of its last finished loop. Everything was up to
/// date then, so the loop reads only what is newer. A new process starts at -1 and looks at everything once.
pub struct Mark {
    snapshot: std::sync::atomic::AtomicI64,
    /// Rows the loop wrote since the ledger's inlined rows last went to files.
    written: std::sync::atomic::AtomicUsize,
    flush_at: usize,
    /// The server's work after a call is one piece of work on the whole lake: one call of this process does it
    /// at a time, the others wait for it and find done what it did. No caller's transaction waits here.
    turn: std::sync::Mutex<()>,
}
impl Mark {
    pub fn new(flush_at: usize) -> Self {
        Mark {
            snapshot: (-1).into(),
            written: 0.into(),
            flush_at,
            turn: std::sync::Mutex::new(()),
        }
    }
}
#[derive(Deserialize)]
struct Fresh {
    list: String,
    name: String,
    run: String,
}
#[derive(Deserialize)]
struct Step {
    kind: String,
    schema_name: String,
    part: String,
    object_name: String,
    run: String,
}

fn begin(s: &Session, actor: &str, reason: &str, call: &str) -> Result<(), Error> {
    s.run("BEGIN", &[])?;
    s.set("actor", &actor)?;
    s.set("reason", &reason)?;
    s.set("call", &call)?;
    s.run(sql!("tx/message"), &[]).map(|_| ())
}

/// Our own commit. The engine's transaction error here is another call that committed first.
fn commit(s: &Session) -> Result<(), Error> {
    s.run("COMMIT", &[]).map(|_| ()).map_err(Error::at_commit)
}

/// The caller's statements in one transaction, with who and why. Only the engine stops it. A caller that ends
/// the transaction itself gets a new one with the same who and why: its call is then more than one snapshot.
fn transact(s: &Session, c: &Call) -> Result<Vec<usize>, Error> {
    begin(s, &c.actor, &c.reason, &c.id)?;
    let mut rows = Vec::new();
    let mut ended = false;
    for (i, statement) in c.statements.iter().enumerate() {
        rows.push(s.run(&statement.text, &[]).map_err(|mut e| {
            e.statement = Some(i + 1);
            e
        })?);
        // inside our transaction the engine accepts only an end of it
        if statement.transaction {
            ended = true;
            begin(s, &c.actor, &c.reason, &c.id)?;
        }
    }
    // a part the caller committed stands: the call is not run again
    match s.run("COMMIT", &[]) {
        Err(e) if !ended => Err(e.at_commit()),
        done => done.map(|_| rows),
    }
}

/// A reading call: the caller's statements in a read-only transaction, without who and why. The engine itself
/// stops a write to the lake in it. Nothing is committed and the server does nothing after it.
fn reading(s: &Session, statements: &[Statement]) -> Result<Vec<Vec<Row>>, Error> {
    s.run("BEGIN TRANSACTION READ ONLY", &[])?;
    let mut answers = Vec::new();
    for (i, statement) in statements.iter().enumerate() {
        match s.rows(&statement.text, &[]) {
            Ok(rows) => answers.push(rows),
            Err(mut e) => {
                let _ = s.run("ROLLBACK", &[]);
                e.statement = Some(i + 1);
                return Err(e);
            }
        }
        // a caller that ended the transaction reads on in a new read-only one
        if statement.transaction {
            s.run("BEGIN TRANSACTION READ ONLY", &[])?;
        }
    }
    s.run("ROLLBACK", &[])?;
    Ok(answers)
}

/// A commit that met another call's commit is answered by running the same thing again, a few times.
fn again<R>(s: &Session, tries: u32, work: impl Fn() -> Result<R, Error>) -> Result<R, Error> {
    let mut tried = 1;
    loop {
        match work() {
            Err(e) if e.conflict && tried < tries => {
                let _ = s.run("ROLLBACK", &[]);
                std::thread::sleep(std::time::Duration::from_millis(15 * u64::from(tried)));
                tried += 1;
            }
            Err(e) => {
                let _ = s.run("ROLLBACK", &[]);
                return Err(e);
            }
            Ok(done) => return Ok(done),
        }
    }
}

/// The server's work after a committed call, and the state of what the call touched.
fn after(
    s: &Session,
    snapshot: Option<i64>,
    tries: u32,
    mark: &Mark,
) -> Result<(u32, State, Vec<Row>), Error> {
    let passes = {
        let _turn = mark
            .turn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        up_to_date(s, tries, mark)?
    };
    s.set("since", &snapshot.unwrap_or(i64::MAX))?;
    let mut state = State::default();
    let row = |pairs: Vec<(&str, serde_json::Value)>| -> Row {
        pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
    };
    for f in s.read::<Fresh>(sql!("answer/state"), &[])? {
        let t = std::time::Instant::now();
        let name = serde_json::Value::from(f.name.clone());
        // a read the engine cannot run is part of the state, with the engine's words
        let read = s
            .rows(&f.run, &[])
            .map_err(|e| serde_json::Value::from(e.message));
        let got = |r: &Row, k: &str| r.get(k).cloned().unwrap_or_default();
        match (f.list.as_str(), read) {
            ("tables", Ok(rows)) => state.tables.push(row(std::iter::once(("table", name))
                .chain(rows.iter().filter_map(|r| {
                    let value = got(r, "value");
                    match got(r, "measure").as_str() {
                        Some("rows") => Some(("rows", value)),
                        Some("filters_stated") => Some(("filters_stated", value)),
                        _ => None,
                    }
                }))
                .collect())),
            ("tables", Err(e)) => state.tables.push(row(vec![("table", name), ("error", e)])),
            ("load_changed", Ok(rows)) => {
                let count = |measure: &str| {
                    rows.iter()
                        .find(|r| got(r, "measure").as_str() == Some(measure))
                        .map_or(0.into(), |r| got(r, "value"))
                };
                let columns: serde_json::Map<String, serde_json::Value> = rows
                    .iter()
                    .filter(|r| got(r, "measure").as_str() == Some("column"))
                    .filter_map(|r| Some((got(r, "note").as_str()?.to_string(), got(r, "value"))))
                    .collect();
                let came = count("rows_came");
                let mut entry = vec![
                    ("table", name),
                    ("rows_came", came.clone()),
                    ("rows_went", count("rows_went")),
                    ("rows_changed", count("rows_changed")),
                ];
                if !columns.is_empty() {
                    entry.push(("columns_changed", columns.into()));
                }
                // what came against what stood is a read of its own, where rows came
                if came != 0
                    && let Some(read) = rows
                        .iter()
                        .find(|r| got(r, "measure").as_str() == Some("read"))
                {
                    entry.push(("read", got(read, "note")));
                }
                state.load_changed.push(row(entry));
            }
            ("load_changed", Err(e)) => state
                .load_changed
                .push(row(vec![("table", name), ("error", e)])),
            ("checks", Ok(rows)) => state.checks.extend(rows.iter().map(|r| {
                row(vec![
                    ("check", name.clone()),
                    ("rows_found", got(r, "value")),
                ])
            })),
            ("checks", Err(e)) => state.checks.push(row(vec![("check", name), ("error", e)])),
            ("filters_broken", Ok(rows)) => state.filters_broken.extend(rows.iter().map(|r| {
                row(vec![
                    ("table", name.clone()),
                    ("filter", got(r, "measure")),
                    ("rows", got(r, "value")),
                ])
            })),
            ("filters_broken", Err(e)) => state
                .filters_broken
                .push(row(vec![("table", name), ("error", e)])),
            ("facts_not_understood", Ok(rows)) => state.facts_not_understood.extend(
                rows.iter()
                    .map(|r| row(vec![("on", name.clone()), ("problem", got(r, "measure"))])),
            ),
            ("views_broken", Err(e)) => state
                .views_broken
                .push(row(vec![("view", name), ("error", e)])),
            _ => {}
        }
        note(t, &f.run);
    }
    Ok((passes, state, s.rows(sql!("answer/failed"), &[])?))
}

fn writing(s: &Session, c: &Call, tries: u32, mark: &Mark) -> Result<Answer, Error> {
    let start = std::time::Instant::now();
    let before = s.one::<Snapshot>(sql!("tx/committed"), &[])?.snapshot;
    let rows = again(s, tries, || transact(s, c))?;
    // a call that changed nothing commits no snapshot
    let snapshot = s
        .one::<Snapshot>(sql!("tx/committed"), &[])?
        .snapshot
        .filter(|after| Some(*after) != before);
    let ms_call = start.elapsed().as_secs_f64() * 1000.0;
    // from here the call is committed, whatever becomes of the server's work after it: that is answered as
    // what could not be done, and the next writing call finds it due
    let (passes, state, failed) = after(s, snapshot, tries, mark).unwrap_or_else(|e| {
        let _ = s.run("ROLLBACK", &[]);
        tracing::warn!(code = ?e.code, error = %e.message, "the work after a committed call did not finish");
        let failed = [
            ("kind", "after the call".into()),
            ("name", "".into()),
            ("error", format!("{:?}: {}", e.code, e.message).into()),
        ];
        let failed = failed.into_iter().map(|(k, v): (&str, serde_json::Value)| (k.to_string(), v));
        (0, State::default(), vec![failed.collect()])
    });
    let ms_loop = start.elapsed().as_secs_f64() * 1000.0 - ms_call;
    Ok(Answer {
        snapshot_id: snapshot,
        rows_changed: rows
            .iter()
            .enumerate()
            .filter(|(_, n)| **n > 0)
            .map(|(i, n)| {
                [("statement", (i + 1).into()), ("rows", (*n).into())]
                    .into_iter()
                    .map(|(k, v): (&str, serde_json::Value)| (k.to_string(), v))
                    .collect()
            })
            .collect(),
        state_after_call: state,
        failed_after_call: failed,
        passes,
        ms: (ms_call, ms_loop),
    })
}

/// The loop: pass after pass until nothing is outdated. Returns the passes it took.
pub fn up_to_date(s: &Session, tries: u32, mark: &Mark) -> Result<u32, Error> {
    use std::sync::atomic::Ordering::SeqCst;
    let mut passes = 1;
    while again(s, tries, || pass(s, mark))? {
        passes += 1;
    }
    // the last pass left nothing outdated at the snapshot it read
    mark.snapshot.store(
        s.one::<Base>("SELECT getvariable('base')::BIGINT AS base", &[])?
            .base,
        SeqCst,
    );
    if mark.written.load(SeqCst) >= mark.flush_at {
        timed(s, sql!("after/flush"))?;
        mark.written.store(0, SeqCst);
    }
    Ok(passes)
}

/// A step, logged with its time.
fn timed(s: &Session, file: &str) -> Result<(), Error> {
    let start = std::time::Instant::now();
    s.run(file, &[])?;
    note(start, file);
    Ok(())
}
fn note(start: std::time::Instant, what: &str) {
    let step = what.lines().next().unwrap_or("");
    tracing::debug!(ms = start.elapsed().as_secs_f64() * 1000.0, step, "step");
}

/// Runs generated steps in the open transaction. False: the engine refused one; the transaction is rolled back
/// and the refusal is stored as that thing's result.
fn steps_run(s: &Session, steps: &[Step], wrote: &mut usize) -> Result<bool, Error> {
    for step in steps {
        let t = std::time::Instant::now();
        let ran = s.run(&step.run, &[]);
        note(t, &step.run);
        if let Ok(rows) = ran {
            *wrote += rows;
        }
        if let Err(e) = ran {
            if e.code != Code::Statement {
                return Err(e);
            }
            // an error ends the transaction: what could not run is stored on its own
            let _ = s.run("ROLLBACK", &[]);
            begin(s, "server", "could not be brought up to date", "")?;
            s.set("kind", &step.kind.as_str())?;
            s.set("schema_name", &step.schema_name.as_str())?;
            s.set("part", &step.part.as_str())?;
            s.set("object_name", &step.object_name.as_str())?;
            s.set(
                "error",
                &format!("{}: {}", e.engine.unwrap_or_default(), e.message).as_str(),
            )?;
            s.run(sql!("after/failed"), &[])?;
            commit(s)?;
            return Ok(false);
        }
    }
    Ok(true)
}

/// One pass, one transaction: the kept tables that are
/// outdated; or, when none is, the measurements and checks that are. A step that cannot run is stored
/// as its result with the engine's error, and the pass starts again without it. True: another pass follows.
fn pass(s: &Session, mark: &Mark) -> Result<bool, Error> {
    let t = std::time::Instant::now();
    begin(s, "server", "brought up to date", "")?;
    note(t, "-- pass: begin and message");
    for file in [sql!("after/base"), sql!("after/unit")] {
        timed(s, file)?;
    }
    if s.one::<Base>("SELECT count(*) AS base FROM _gloss_unit", &[])?
        .base
        == 0
    {
        s.run("ROLLBACK", &[])?;
        return Ok(false);
    }
    for file in [
        sql!("after/fact"),
        sql!("after/reads"),
        sql!("after/kept"),
        sql!("after/build_due"),
    ] {
        timed(s, file)?;
    }
    let t = std::time::Instant::now();
    let mut steps = s.read::<Step>(sql!("after/filters"), &[])?;
    note(t, "generator: filters");
    if steps.is_empty() {
        // what each due view delivers is read first: the statements after it depend on its columns
        let delivered = s.read::<Step>(sql!("after/build_in"), &[])?;
        let mut none = 0;
        if !steps_run(s, &delivered, &mut none)? {
            return Ok(true);
        }
        steps = s.read::<Step>(sql!("after/build"), &[])?;
    }
    if steps.is_empty() {
        let t = std::time::Instant::now();
        steps = s.read::<Step>(sql!("after/results"), &[])?;
        note(t, "generator: results");
    }
    let mut wrote = 0;
    if !steps.is_empty() && !steps_run(s, &steps, &mut wrote)? {
        return Ok(true);
    }
    let t = std::time::Instant::now();
    commit(s)?;
    note(t, "COMMIT");
    mark.written
        .fetch_add(wrote, std::sync::atomic::Ordering::SeqCst);
    Ok(true)
}

/// A writing call: the caller's statements in one transaction with who and why, the server's work after
/// it, and the answer.
pub fn call(s: &Session, c: &Call, tries: u32, mark: &Mark) -> Result<Answer, Error> {
    let start = std::time::Instant::now();
    let done = writing(s, c, tries, mark);
    let snapshot_id = done.as_ref().ok().and_then(|a| a.snapshot_id);
    let passes = done.as_ref().ok().map(|a| a.passes);
    log(
        "write",
        &c.actor,
        c.statements.len(),
        start,
        done.as_ref().err(),
        snapshot_id,
        passes,
    );
    done
}

/// A reading call: the caller's statements in a read-only transaction. Nothing is committed.
pub fn read(s: &Session, statements: &[Statement]) -> Result<Vec<Vec<Row>>, Error> {
    let start = std::time::Instant::now();
    let done = reading(s, statements);
    log(
        "read",
        "",
        statements.len(),
        start,
        done.as_ref().err(),
        None,
        None,
    );
    done
}

/// One line per call: no statement text and no data rows.
fn log(
    call_kind: &str,
    actor: &str,
    statement_count: usize,
    start: std::time::Instant,
    error: Option<&Error>,
    snapshot_id: Option<i64>,
    passes: Option<u32>,
) {
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    let code = error.map(|e| format!("{:?}", e.code).to_lowercase());
    let engine_error_kind = error.and_then(|e| e.engine.clone());
    let statement_number = error.and_then(|e| e.statement);
    tracing::info!(
        call_kind,
        actor,
        statement_count,
        ms,
        code,
        engine_error_kind,
        statement_number,
        snapshot_id,
        passes,
        "call"
    );
}

/// The lake as an interface uses it: a writing call and a reading call.
pub struct Lake {
    db: Db,
    mark: std::sync::Arc<Mark>,
    calls: std::sync::atomic::AtomicU64,
}

impl Lake {
    /// `catalog`: a `.ducklake` file or `postgres:…`; `data_path`: where the lake's files are.
    pub fn open(catalog: &str, data_path: &str, limits: Limits) -> Result<Lake, Error> {
        Ok(Lake {
            db: open(catalog, data_path, limits)?,
            mark: std::sync::Arc::new(Mark::new(1000)),
            calls: 0.into(),
        })
    }

    /// The caller's statements in one transaction with who and why; the answer says what the call left.
    pub async fn write(
        &self,
        actor: &str,
        reason: &str,
        statements: &str,
    ) -> Result<Answer, Error> {
        let statements = statements_of(&self.db, statements)?;
        let number = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let c = Call {
            actor: actor.to_string(),
            reason: reason.to_string(),
            id: format!("{}-{number}", std::process::id()),
            statements,
        };
        let (mark, tries) = (std::sync::Arc::clone(&self.mark), self.db.limits.tries);
        self.db.write(move |s| call(s, &c, tries, &mark)).await
    }

    /// The caller's statements in a read-only transaction: the rows of each. It ends when `caller` goes.
    pub async fn read(
        &self,
        caller: glossdb_engine::Caller,
        statements: &str,
    ) -> Result<Vec<Vec<Row>>, Error> {
        let statements = statements_of(&self.db, statements)?;
        self.db.read(caller, move |s| read(s, &statements)).await
    }

    /// Take on no further call and wait for those that run.
    pub async fn close(&self) {
        self.db.close().await;
    }
}
