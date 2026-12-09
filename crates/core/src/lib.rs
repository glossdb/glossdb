//! The core: a call that writes with who and why, or reads; the server's work after a writing call; the
//! answer. The SQL is in `sql/`; this puts the files in order and says what an error means.

#![warn(clippy::unwrap_used)]

use serde::Deserialize;

mod door;

use glossdb_engine::{Code, Db, Error, Limits, Own, Row, Session};

macro_rules! sql {
    ($file:literal) => {
        include_str!(concat!("../sql/", $file, ".sql"))
    };
}

/// The schema the server keeps in the lake for itself.
pub const OWN: &str = "gloss";

/// Open the lake. A new lake gets the server's own vocabulary, views and macros.
pub fn open(catalog: &str, data_path: &str, limits: Limits) -> Result<Db, Error> {
    let fill = |s: &Session| {
        s.script(sql!("lake"))?;
        s.script(sql!("ledger"))?;
        s.script(sql!("views"))?;
        s.script(sql!("reads"))
    };
    Db::open(
        catalog,
        data_path,
        limits,
        &Own {
            schema: OWN,
            fill: &fill,
        },
    )
}

#[derive(Deserialize)]
struct Run {
    run: String,
}
/// The statements a file generates, each run: how many there were.
fn generated(s: &Session, file: &str) -> Result<usize, Error> {
    let steps = s.read::<Run>(file, &[])?;
    for step in &steps {
        s.run(&step.run, &[])?;
    }
    Ok(steps.len())
}

/// One statement of a caller, and what the engine's parser calls it: a transaction statement, a statement that
/// creates something.
pub struct Statement {
    pub text: String,
    pub transaction: bool,
    pub creates: bool,
    pub alters: bool,
}
fn statements_of(db: &Db, text: &str) -> Result<Vec<Statement>, Error> {
    let pieces = db.pieces(text)?.into_iter();
    Ok(pieces
        .map(|(text, kind)| Statement {
            text,
            transaction: kind == glossdb_engine::StatementType::Transaction,
            creates: kind == glossdb_engine::StatementType::Create,
            alters: kind == glossdb_engine::StatementType::Alter,
        })
        .collect())
}

/// What a caller reads under polyglot's words when a view was not accepted.
const NOT_READ: &str = "The engine accepts this view, but what each of its columns comes from could not be read, and \
a view enters the lake only with that. Nothing of the call was stored. Write the view more plainly and send the call \
again: name the columns instead of a star, give a subquery a name, or put a step into a view of its own under `_build`.";

#[derive(Deserialize)]
struct Newest {
    view: Option<i64>,
}
/// The newest view the engine holds in the lake, the open transaction's among them.
fn newest_view(s: &Session) -> Result<Option<i64>, Error> {
    let newest =
        "SELECT max(view_oid)::BIGINT AS view FROM duckdb_views() WHERE database_name = 'lake'";
    Ok(s.one::<Newest>(newest, &[])?.view)
}

#[derive(Deserialize)]
struct Column {
    column_name: String,
    column_type: String,
}

/// What the server does for a statement the engine has just run, in the same transaction. A new source or
/// contract gets its part for the metadata about it, so the statements after this one may write there. A view
/// is read: what its query reads, column by column, is kept in that metadata; a renamed view takes its reading
/// along. `Err` holds why a view could not be read.
fn at_the_door(
    s: &Session,
    made: door::Made,
    statement: &str,
) -> Result<Result<(), String>, Error> {
    match made {
        door::Made::Schema(schema) => {
            s.set("schema_name", &schema.as_str())?;
            s.run(sql!("metadata/named"), &[])?;
            generated(s, sql!("metadata/parts"))?;
        }
        door::Made::View { view, query } if ![OWN, "main"].contains(&view.schema.as_str()) => {
            let names = match door::names(&query) {
                Ok(names) => names,
                Err(why) => return Ok(Err(why)),
            };
            // what the engine knows of each table and view the query names, the call's own among them
            let mut columns = Vec::new();
            for named in &names {
                let asked = format!(
                    "SELECT column_name, column_type FROM (DESCRIBE FROM {})",
                    named.sql()
                );
                let known = s.read::<Column>(&asked, &[]).unwrap_or_default();
                columns.push(
                    known
                        .into_iter()
                        .map(|c| (c.column_name, c.column_type))
                        .collect(),
                );
            }
            let reading = match door::reading(&query, &names, &columns) {
                Ok(reading) => reading,
                Err(why) => return Ok(Err(why)),
            };
            s.set("schema_name", &view.schema.as_str())?;
            s.set("part", &view.part.as_str())?;
            s.set("object_name", &view.name.as_str())?;
            s.set("statement", &statement.trim())?;
            s.set("reads", &door::reads(&names).to_string().as_str())?;
            s.set("reading", &reading.to_string().as_str())?;
            generated(s, sql!("door/reading"))?;
        }
        door::Made::Renamed { from, to } if ![OWN, "main"].contains(&from.schema.as_str()) => {
            s.set("schema_name", &from.schema.as_str())?;
            s.set("part", &from.part.as_str())?;
            s.set("from_name", &from.name.as_str())?;
            s.set("object_name", &to.name.as_str())?;
            generated(s, sql!("door/renamed"))?;
        }
        _ => {}
    }
    Ok(Ok(()))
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
    /// A fact on what the call touched whose property or value the vocabulary does not know.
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
    /// Rows the loop wrote since the inlined rows of our tables last went to files.
    written: std::sync::atomic::AtomicUsize,
    flush_at: usize,
}
impl Mark {
    pub fn new(flush_at: usize) -> Self {
        Mark {
            snapshot: (-1).into(),
            written: 0.into(),
            flush_at,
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

/// The caller's statements in one transaction, with who and why. Only the engine stops it. A caller that ends
/// the transaction itself gets a new one with the same who and why: its call is then more than one snapshot.
fn transact(s: &Session, c: &Call) -> Result<Vec<usize>, Error> {
    begin(s, &c.actor, &c.reason, &c.id)?;
    let mut rows = Vec::new();
    for (i, statement) in c.statements.iter().enumerate() {
        let at = |mut e: Error| {
            e.statement = Some(i + 1);
            e
        };
        // polyglot reads a statement that creates or alters; the engine judges it. Where polyglot cannot read a
        // statement, the engine says whether it made a view: its newest view is then another than before
        let read = (statement.creates || statement.alters).then(|| door::made(&statement.text));
        let unread = matches!(read, Some(Err(_))) && statement.creates;
        let view_before = if unread {
            newest_view(s).map_err(at)?
        } else {
            None
        };
        rows.push(s.run(&statement.text, &[]).map_err(at)?);
        let not_read = match read {
            Some(Ok(Some(made))) => at_the_door(s, made, &statement.text).map_err(at)?.err(),
            Some(Err(why)) if unread && newest_view(s).map_err(at)? != view_before => Some(why),
            _ => None,
        };
        if let Some(why) = not_read {
            return Err(at(Error::new(
                Code::Statement,
                format!("{why}\n{NOT_READ}"),
            )));
        }
        // inside our transaction the engine accepts only an end of it
        if statement.transaction {
            begin(s, &c.actor, &c.reason, &c.id)?;
        }
    }
    s.run("COMMIT", &[])?;
    Ok(rows)
}

/// How much of its rows a reading call answers. `None` for the server's own reads: all of them.
pub type Most = Option<(usize, usize)>;

/// The rows of a reading call, and for each statement that had more than the answer takes: its number, the rows
/// answered, and what to do.
pub struct Read {
    pub results: Vec<Vec<Row>>,
    pub cut: Vec<Row>,
}

/// A reading call: the caller's statements in a read-only transaction, without who and why. The engine itself
/// stops a write to the lake in it. Nothing is committed and the server does nothing after it.
fn reading(s: &Session, statements: &[Statement], most: Most) -> Result<Read, Error> {
    s.run("BEGIN TRANSACTION READ ONLY", &[])?;
    let (most, mut room) = most.unwrap_or((usize::MAX, usize::MAX));
    let mut read = Read {
        results: Vec::new(),
        cut: Vec::new(),
    };
    for (i, statement) in statements.iter().enumerate() {
        match s.rows_within(&statement.text, &[], most, &mut room) {
            Ok((rows, more)) => {
                if more {
                    let said = [
                        ("statement", (i + 1).into()),
                        ("rows_answered", rows.len().into()),
                        (
                            "more",
                            "there are more rows than one answer takes, or the next row alone is larger: aggregate, filter, page with LIMIT and OFFSET, or read a part of a long text with substr"
                                .into()),
                    ];
                    read.cut.push(
                        said.into_iter()
                            .map(|(k, v): (&str, serde_json::Value)| (k.to_string(), v))
                            .collect(),
                    );
                }
                read.results.push(rows);
            }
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
    Ok(read)
}

/// What the engine stopped leaves no open transaction behind.
fn or_rolled_back<R>(s: &Session, done: Result<R, Error>) -> Result<R, Error> {
    if done.is_err() {
        let _ = s.run("ROLLBACK", &[]);
    }
    done
}

/// A schema without its part for the metadata gets it, by DuckLake's record: one made in a way the server did not
/// see at the door. One transaction, and none where no part is missing.
fn metadata(s: &Session) -> Result<(), Error> {
    timed(s, sql!("metadata/due"))?;
    let t = std::time::Instant::now();
    let steps = s.read::<Run>(sql!("metadata/parts"), &[])?;
    note(t, "generator: metadata parts");
    let t = std::time::Instant::now();
    if !steps.is_empty() {
        begin(s, "server", "a schema gets its part for the metadata", "")?;
        for step in &steps {
            s.run(&step.run, &[])?;
        }
        s.run("COMMIT", &[])?;
    }
    note(t, "-- metadata: written");
    Ok(())
}

/// The server's work after a committed call, and the state of what the call touched.
fn after(s: &Session, snapshot: Option<i64>, mark: &Mark) -> Result<(u32, State, Vec<Row>), Error> {
    let passes = up_to_date(s, mark)?;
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
    // what the server could not do, for the sources and contracts it worked on after this call
    let mut failed = Vec::new();
    for read in s.read::<Run>(sql!("answer/failed"), &[])? {
        failed.extend(s.rows(&read.run, &[])?);
    }
    Ok((passes, state, failed))
}

fn writing(s: &Session, c: &Call, mark: &Mark) -> Result<Answer, Error> {
    let start = std::time::Instant::now();
    let before = s.one::<Snapshot>(sql!("tx/committed"), &[])?.snapshot;
    let rows = or_rolled_back(s, transact(s, c))?;
    // a call that changed nothing commits no snapshot
    let snapshot = s
        .one::<Snapshot>(sql!("tx/committed"), &[])?
        .snapshot
        .filter(|after| Some(*after) != before);
    let ms_call = start.elapsed().as_secs_f64() * 1000.0;
    // from here the call is committed, whatever becomes of the server's work after it: that is answered as
    // what could not be done, and the next writing call finds it due
    let (passes, state, failed) = after(s, snapshot, mark).unwrap_or_else(|e| {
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
pub fn up_to_date(s: &Session, mark: &Mark) -> Result<u32, Error> {
    use std::sync::atomic::Ordering::SeqCst;
    or_rolled_back(s, metadata(s))?;
    s.set("mark", &mark.snapshot.load(SeqCst))?;
    s.run(sql!("after/worked"), &[])?;
    let mut passes = 1;
    while or_rolled_back(s, pass(s, mark))? {
        passes += 1;
    }
    // the last pass left nothing outdated at the snapshot it read
    mark.snapshot.store(
        s.one::<Base>("SELECT getvariable('base')::BIGINT AS base", &[])?
            .base,
        SeqCst,
    );
    if mark.written.load(SeqCst) >= mark.flush_at {
        let t = std::time::Instant::now();
        generated(s, sql!("metadata/flush"))?;
        note(t, "-- metadata: flush");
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
            // a row view the server wrote is read like a caller's view
            if step.kind == "filters"
                && let Some(why) = match door::made(&step.run) {
                    Ok(Some(made)) => at_the_door(s, made, &step.run)?.err(),
                    Ok(None) => None,
                    Err(why) => Some(why),
                }
            {
                tracing::warn!(
                    view = step.object_name,
                    why,
                    "a row view was not read at the door"
                );
            }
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
            generated(s, sql!("after/failed"))?;
            s.run("COMMIT", &[])?;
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
    for file in [sql!("after/base"), sql!("after/candidate")] {
        timed(s, file)?;
    }
    let t = std::time::Instant::now();
    generated(s, sql!("after/rows"))?;
    note(t, "generator: the runs, comments and loads of this pass");
    timed(s, sql!("after/unit"))?;
    if s.one::<Base>("SELECT count(*) AS base FROM _gloss_unit", &[])?
        .base
        == 0
    {
        s.run("ROLLBACK", &[])?;
        return Ok(false);
    }
    let t = std::time::Instant::now();
    generated(s, sql!("after/fact"))?;
    note(t, "generator: the metadata of this pass");
    for file in [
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
    s.run("COMMIT", &[])?;
    note(t, "COMMIT");
    mark.written
        .fetch_add(wrote, std::sync::atomic::Ordering::SeqCst);
    Ok(true)
}

/// A writing call: the caller's statements in one transaction with who and why, the server's work after
/// it, and the answer.
pub fn call(s: &Session, c: &Call, mark: &Mark) -> Result<Answer, Error> {
    let start = std::time::Instant::now();
    let done = writing(s, c, mark);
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
pub fn read(s: &Session, statements: &[Statement], most: Most) -> Result<Read, Error> {
    let start = std::time::Instant::now();
    let done = reading(s, statements, most);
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
        let mark = std::sync::Arc::clone(&self.mark);
        self.db.write(move |s| call(s, &c, &mark)).await
    }

    /// The caller's statements in a read-only transaction: the rows of each. It ends when `caller` goes.
    pub async fn read(
        &self,
        caller: glossdb_engine::Caller,
        statements: &str,
    ) -> Result<Vec<Vec<Row>>, Error> {
        let statements = statements_of(&self.db, statements)?;
        let all = self.db.read(caller, move |s| read(s, &statements, None));
        Ok(all.await?.results)
    }

    /// As `read`, for a caller: up to the rows and the size one answer takes, with what was cut named.
    pub async fn read_for_caller(
        &self,
        caller: glossdb_engine::Caller,
        statements: &str,
    ) -> Result<Read, Error> {
        let statements = statements_of(&self.db, statements)?;
        let most = Some((self.db.limits.answer_rows, self.db.limits.answer_chars));
        self.db
            .read(caller, move |s| read(s, &statements, most))
            .await
    }

    /// Take on no further call and wait for those that run.
    pub async fn close(&self) {
        self.db.close().await;
    }
}
