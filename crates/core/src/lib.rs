//! The core: a call that writes with who and why, or reads; the server's work after a writing call; the
//! answer. The SQL is in `sql/`; this puts the files in order and says what an error means.

#![warn(clippy::unwrap_used)]

use serde::Deserialize;

mod door;
mod functions;

use glossdb_engine::{Code, Db, Error, Limits, Own, Row, Session};

macro_rules! sql {
    ($file:literal) => {
        include_str!(concat!("../sql/", $file, ".sql"))
    };
}

/// The schema the server keeps in the lake for itself.
pub const OWN: &str = "gloss";

/// Open the lake. A new lake gets the server's own vocabulary, views and macros. `init`: the statements the
/// engine starts with; they attach the lake.
pub fn open(init: &str, limits: Limits, mark: &Mark) -> Result<Db, Error> {
    let fill = |s: &Session| {
        s.script(sql!("lake"))?;
        s.script(sql!("ledger"))?;
        s.script(sql!("views"))?;
        s.script(sql!("reads"))
    };
    Db::open(
        init,
        limits,
        &Own {
            schema: OWN,
            fill: &fill,
            functions: &functions::ALL,
            memory: sql!("model/open"),
            ready: &|s| sync(s, mark),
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
}
fn statements_of(db: &Db, text: &str) -> Result<Vec<Statement>, Error> {
    let pieces = db.pieces(text)?.into_iter();
    Ok(pieces
        .map(|(text, kind)| Statement {
            text,
            transaction: kind == glossdb_engine::StatementType::Transaction,
            creates: kind == glossdb_engine::StatementType::Create,
        })
        .collect())
}

/// What a caller reads under polyglot's words when a view was not accepted.
const NOT_READ: &str = "The engine accepts this view, but what each of its columns comes from could not be read, and \
a view enters the lake only with that. Nothing of the call was stored. Write the view more plainly and send the call \
again: name the columns instead of a star, give a subquery a name, or put a step into a view of its own under `_build`.";

/// What a caller reads under polyglot's words when a statement that creates something was not accepted.
const NOT_PARSED: &str = "The engine accepts this statement, but the server could not read it, and what creates \
something enters the lake only when it is read. Nothing of the call was stored. Write it in another form and send \
the call again: SELECT before FROM, the columns by name instead of a star expression.";

/// What a caller reads after the name of a table or macro that a view or a macro names without its schema.
const INCOMPLETE: &str = "is named without its schema. What the engine takes for such a name depends on what else is \
there, and changes when something of that name is made. Nothing of the call was stored. Write `<schema>.<name>` and \
send the call again.";

/// What a caller reads after the name of a macro that has the name of a function of the engine.
const TAKEN: &str = "is a function of the engine. A macro of that name would change what the views beside it return \
that call the function. Nothing of the call was stored. Give the macro another name and send the call again.";

#[derive(Deserialize)]
struct Name {
    name: String,
}
/// The first table, view or macro of the lake that a query names without its schema.
fn incomplete(s: &Session, query: &str, tables: &[door::Named]) -> Result<Option<String>, Error> {
    let said = |name: Name| Some(format!("{} {INCOMPLETE}", name.name));
    for table in tables.iter().filter(|n| n.place.is_none()) {
        if let Some(there) = s.read(sql!("metadata/there"), &[&table.written])?.pop() {
            return Ok(said(there));
        }
    }
    // the query was read already: what could not be read is said where it was
    let calls = serde_json::json!(door::calls(query).unwrap_or_default()).to_string();
    // the engine lists functions in 5 ms: only where one is called that is not its own
    if s.read::<Name>(sql!("metadata/calls"), &[&calls])?
        .is_empty()
    {
        return Ok(None);
    }
    Ok(s.read(sql!("metadata/incomplete"), &[&calls])?
        .pop()
        .and_then(said))
}

#[derive(Deserialize)]
struct Macro {
    name: String,
    query: String,
    taken: bool,
}

#[derive(Deserialize)]
struct Column {
    column_name: String,
    column_type: String,
}

/// What the server does for a statement the engine has just run, in the same transaction. A new source or
/// contract gets its part for the metadata about it, so the statements after this one may write there. A view
/// is read, to see that its lineage can be read later; nothing of the reading is kept. `Err` holds why a view could
/// not be read.
// FIXME: the two readings are of two texts. Here polyglot reads its own rendering of the caller's query; the model
// reads the text DuckDB printed and DuckLake stored. A view could be accepted here and not be read there, or the
// other way round; none was found. To settle: read the engine's text of the view here, inside the transaction.
// TODO: polyglot-sql reads a new view twice, here to accept it and after the commit for the model (`model/columns`,
// about 1 ms each). The reading here could be kept, in memory or a cache, and handed to the model.
fn at_the_door(s: &Session, made: door::Made) -> Result<Result<(), String>, Error> {
    match made {
        door::Made::Schema(schema) => {
            s.set("schema_name", &schema.as_str())?;
            s.run(sql!("metadata/named"), &[])?;
            generated(s, sql!("metadata/parts"))?;
        }
        door::Made::View { view, query } if view.schema != OWN => {
            let names = match door::names(&query) {
                Ok(names) => names,
                Err(why) => return Ok(Err(format!("{why}\n{NOT_READ}"))),
            };
            if let Some(why) = incomplete(s, &query, &names)? {
                return Ok(Err(why));
            }
            if view.schema == "main" {
                return Ok(Ok(()));
            }
            // what the engine knows of each table and view the query names, the call's own among them
            let mut columns = Vec::new();
            for named in &names {
                let asked = format!(
                    "SELECT column_name, column_type FROM (DESCRIBE FROM {})",
                    named.sql()
                );
                // the engine made the view from these names: an error here is ours and stops the call, since
                // a failed statement ends the caller's transaction
                let known = s.read::<Column>(&asked, &[])?;
                columns.push(
                    known
                        .into_iter()
                        .map(|c| (c.column_name, c.column_type))
                        .collect(),
                );
            }
            let t = std::time::Instant::now();
            let read = door::reading(&query, &names, &columns);
            // where a slow call's time went: polyglot's analysis grows faster than the query with a wide UNION
            tracing::debug!(
                ms = t.elapsed().as_secs_f64() * 1000.0,
                characters = query.len(),
                read = read.is_ok(),
                "view read at the door"
            );
            if let Err(why) = read {
                return Ok(Err(format!("{why}\n{NOT_READ}")));
            }
        }
        // a macro's text is read with the views that call it
        door::Made::Text => {
            for made in s.read::<Macro>(sql!("metadata/macros"), &[])? {
                let names = match door::names(&made.query) {
                    Ok(names) => names,
                    Err(why) => return Ok(Err(format!("{why}\n{NOT_PARSED}"))),
                };
                if made.taken {
                    return Ok(Err(format!("{} {TAKEN}", made.name)));
                }
                if let Some(why) = incomplete(s, &made.query, &names)? {
                    return Ok(Err(why));
                }
            }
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
    /// Milliseconds: the caller's transaction, and the server's work after it with the answer.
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
    snapshot: i64,
}

/// What the process counts between calls: the rows the server wrote since the inlined rows of our tables last
/// went to files.
pub struct Mark {
    written: std::sync::atomic::AtomicUsize,
    flush_at: usize,
    /// Held while the server's model is brought up to the lake: the model is the process's own, and two calls
    /// that find it behind at the same moment would both write it.
    model: std::sync::Mutex<()>,
}
impl Mark {
    pub fn new(flush_at: usize) -> Self {
        Mark {
            written: 0.into(),
            flush_at,
            model: std::sync::Mutex::new(()),
        }
    }
}
#[derive(Deserialize)]
struct Fresh {
    list: String,
    name: String,
    run: String,
}
/// One thing the server does after a call: a table it fills (`run`: the name its delivery is read into) or a row
/// view it writes (`run`: the statement).
#[derive(Deserialize)]
struct Step {
    kind: String,
    schema_name: String,
    part: String,
    object_name: String,
    run: String,
}

#[derive(Deserialize)]
struct Moved {
    snapshot_id: i64,
    at: i64,
}
/// Brings the server's model (`gloss_model`: who reads whom, the columns of views) up to the lake, where the lake's
/// definitions moved since it was last done. In a transaction of its own: the engine lets one transaction write one
/// database. When the lake is opened, which fills it, and after each commit of a writing call, before the server
/// reads on. A lake changed from outside this process is not looked for.
fn sync(s: &Session, mark: &Mark) -> Result<(), Error> {
    let _one_at_a_time = mark.model.lock().unwrap_or_else(|e| e.into_inner());
    let Some(moved) = s.read::<Moved>(sql!("model/moved"), &[])?.pop() else {
        return Ok(());
    };
    let t = std::time::Instant::now();
    s.set("model_at", &moved.at)?;
    s.set("model_to", &moved.snapshot_id)?;
    s.run("BEGIN", &[])?;
    or_rolled_back(s, s.script(sql!("model/sync")))?;
    s.run("COMMIT", &[])?;
    note(t, "-- the model, brought up to the lake");
    Ok(())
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
        // polyglot reads a statement that creates; the engine judges it first, and its error is the
        // answer. What the engine accepts and creates something enters only when polyglot read it
        let read = statement.creates.then(|| door::made(&statement.text));
        rows.push(s.run(&statement.text, &[]).map_err(at)?);
        let not_read = match read {
            Some(Ok(Some(made))) => at_the_door(s, made).map_err(at)?.err(),
            Some(Err(why)) if statement.creates => Some(format!("{why}\n{NOT_PARSED}")),
            _ => None,
        };
        if let Some(message) = not_read {
            return Err(at(Error::new(Code::Statement, message)));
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

/// The server's work after a committed call, and the state of what the call changed.
fn after(s: &Session, since: i64, mark: &Mark) -> Result<(State, Vec<Row>), Error> {
    let t = std::time::Instant::now();
    sync(s, mark)?;
    s.set("since", &since)?;
    let mut state = State::default();
    if !work(s, mark)? {
        return Ok((state, Vec::new()));
    }
    note(t, "after: the server's work");
    let row = |pairs: Vec<(&str, serde_json::Value)>| -> Row {
        pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
    };
    let t = std::time::Instant::now();
    let reads = s.read::<Fresh>(sql!("answer/state"), &[])?;
    note(t, "answer: which reads give the state");
    for f in reads {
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
                // the lines the reader left out, where it kept them
                if count("rows_rejected") != 0 {
                    entry.push(("rows_rejected", count("rows_rejected")));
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
                    ("leaves_out", got(r, "leaves_out")),
                ])
            })),
            ("filters_broken", Err(e)) => state
                .filters_broken
                .push(row(vec![("table", name), ("error", e)])),
            ("facts_not_understood", Ok(rows)) => state.facts_not_understood.extend(
                rows.iter()
                    .map(|r| row(vec![("on", got(r, "on")), ("problem", got(r, "measure"))])),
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
    Ok((state, failed))
}

fn writing(s: &Session, c: &Call, mark: &Mark) -> Result<Answer, Error> {
    let start = std::time::Instant::now();
    let before = s.one::<Snapshot>(sql!("tx/snapshot"), &[])?.snapshot;
    let done = or_rolled_back(s, transact(s, c));
    // a call that changed nothing commits no snapshot
    let now = s.one::<Snapshot>(sql!("tx/snapshot"), &[])?.snapshot;
    let rows = match done {
        Ok(rows) => rows,
        Err(stopped) => {
            // a call that ended a transaction of its own before it stopped has committed that part: the server's
            // work for it is done now, there is no later call that would find it
            if now != before
                && let Err(e) = after(s, before, mark)
            {
                let _ = s.run("ROLLBACK", &[]);
                tracing::warn!(code = ?e.code, error = %e.message, "the work after a partly committed call did not finish");
            }
            return Err(stopped);
        }
    };
    let ms_call = start.elapsed().as_secs_f64() * 1000.0;
    // from here the call is committed, whatever becomes of the server's work after it: that is answered as
    // what could not be done
    let (state, failed) = if now == before {
        (State::default(), Vec::new())
    } else {
        after(s, before, mark).unwrap_or_else(|e| {
            let _ = s.run("ROLLBACK", &[]);
            tracing::warn!(code = ?e.code, error = %e.message, "the work after a committed call did not finish");
            let failed = [
                ("kind", "after the call".into()),
                ("name", "".into()),
                ("error", format!("{:?}: {}", e.code, e.message).into()),
            ];
            let failed = failed.into_iter().map(|(k, v): (&str, serde_json::Value)| (k.to_string(), v));
            (State::default(), vec![failed.collect()])
        })
    };
    let ms_after = start.elapsed().as_secs_f64() * 1000.0 - ms_call;
    Ok(Answer {
        snapshot_id: (now != before).then_some(now),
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
        ms: (ms_call, ms_after),
    })
}

/// The server's work after a call, made as one plan from what the call touched and run once: the tables to fill,
/// in their order, then the row views to write. False: the call concerns no source and no contract, and there is
/// nothing to answer. What the call touched is read again at the end, with the server's own work, for the answer.
fn work(s: &Session, mark: &Mark) -> Result<bool, Error> {
    s.set("planned", &true)?;
    s.script(sql!("plan/touched"))?;
    s.script(sql!("plan/concerned"))?;
    if generated(s, sql!("plan/facts"))? == 0 {
        return Ok(false);
    }
    s.script(sql!("plan/build"))?;
    let builds = s.read::<Step>(
        "SELECT 'build' AS kind, schema_name, part, object_name, delivered AS run FROM _gloss_build ORDER BY after, delivered",
        &[],
    )?;
    let mut refused = Vec::new();
    let mut wrote = each_or_its_refusal(s, &builds, &mut refused, &|build| {
        // what the view delivers is read first: the statements after it depend on its columns
        s.set("delivered", &build.run.as_str())?;
        generated(s, sql!("plan/build_in"))?;
        let mut rows = 0;
        for step in s.read::<Run>(sql!("plan/build_run"), &[])? {
            rows += s.run(&step.run, &[])?;
        }
        Ok(rows)
    })?;
    // a table that came is in the model before its row view is written
    sync(s, mark)?;
    let views = s.read::<Step>(sql!("plan/row_views"), &[])?;
    wrote += each_or_its_refusal(s, &views, &mut refused, &|view| s.run(&view.run, &[]))?;
    // a row view is tried whenever its text is not the one its rules give: refused before and not now, it is over
    let before = s.read::<Step>(
        "SELECT 'filters' AS kind, schema_name, part, object_name, '' AS run FROM _gloss_refused",
        &[],
    )?;
    let place = |step: &Step| {
        (
            step.schema_name.clone(),
            step.part.clone(),
            step.object_name.clone(),
        )
    };
    let over: Vec<_> = before
        .iter()
        .filter(|b| !refused.iter().any(|(r, _)| place(r) == place(b)))
        .map(|b| (b, None))
        .collect();
    store_outcomes(s, "brought up to date", &over)?;
    let refused: Vec<_> = refused
        .into_iter()
        .map(|(step, e)| {
            let words = format!("{}: {}", e.engine.unwrap_or_default(), e.message);
            (step, Some(words))
        })
        .collect();
    store_outcomes(s, "could not be brought up to date", &refused)?;
    if !builds.is_empty() || !views.is_empty() {
        sync(s, mark)?;
        s.set("planned", &false)?;
        s.script(sql!("plan/touched"))?;
    }
    use std::sync::atomic::Ordering::SeqCst;
    if mark.written.fetch_add(wrote, SeqCst) + wrote >= mark.flush_at {
        let t = std::time::Instant::now();
        generated(s, sql!("metadata/flush"))?;
        note(t, "-- metadata: flush");
        mark.written.store(0, SeqCst);
    }
    Ok(true)
}

/// Steps of the server, in their order: the rows they wrote. They are one transaction. The engine's error ends it,
/// so where it refuses a step, those before it run once more and are committed without it, and the work goes on
/// after it: a step runs twice at most. What was refused is added to `refused`.
fn each_or_its_refusal<'a>(
    s: &Session,
    steps: &'a [Step],
    refused: &mut Vec<(&'a Step, Error)>,
    run: &dyn Fn(&Step) -> Result<usize, Error>,
) -> Result<usize, Error> {
    let mut wrote = 0;
    let mut rest = steps;
    while !rest.is_empty() {
        let (rows, stopped) = up_to_a_refusal(s, rest, run)?;
        wrote += rows;
        let Some((at, e)) = stopped else { break };
        refused.push((&rest[at], e));
        rest = &rest[at + 1..];
    }
    Ok(wrote)
}

/// Outcomes of steps, stored in one commit: the engine's words where it refused one, no error where an earlier
/// refusal is over.
fn store_outcomes(
    s: &Session,
    why: &str,
    outcomes: &[(&Step, Option<String>)],
) -> Result<(), Error> {
    if outcomes.is_empty() {
        return Ok(());
    }
    begin(s, "server", why, "")?;
    for (step, error) in outcomes {
        s.set("kind", &step.kind.as_str())?;
        s.set("schema_name", &step.schema_name.as_str())?;
        s.set("part", &step.part.as_str())?;
        s.set("object_name", &step.object_name.as_str())?;
        s.set("error", &error.as_deref())?;
        generated(s, sql!("plan/outcome"))?;
    }
    s.run("COMMIT", &[]).map(|_| ())
}

/// The steps up to the first one the engine refuses, committed: the rows they wrote, and which was refused, why.
fn up_to_a_refusal(
    s: &Session,
    steps: &[Step],
    run: &dyn Fn(&Step) -> Result<usize, Error>,
) -> Result<(usize, Option<(usize, Error)>), Error> {
    let mut stopped: Option<(usize, Error)> = None;
    loop {
        let before = stopped.as_ref().map_or(steps.len(), |(at, _)| *at);
        if before == 0 {
            return Ok((0, stopped));
        }
        begin(s, "server", "brought up to date", "")?;
        let mut wrote = 0;
        let mut refusal = None;
        for (at, step) in steps[..before].iter().enumerate() {
            let t = std::time::Instant::now();
            let ran = run(step);
            note(
                t,
                &format!("{} {}.{}", step.kind, step.schema_name, step.object_name),
            );
            match ran {
                Ok(rows) => wrote += rows,
                Err(e) if e.code == Code::Statement => {
                    refusal = Some((at, e));
                    break;
                }
                Err(e) => return or_rolled_back(s, Err(e)),
            }
        }
        if refusal.is_none() {
            s.run("COMMIT", &[])?;
            return Ok((wrote, stopped));
        }
        let _ = s.run("ROLLBACK", &[]);
        stopped = refusal;
    }
}

/// A step, logged with its time.
fn note(start: std::time::Instant, what: &str) {
    let step = what.lines().next().unwrap_or("");
    tracing::debug!(ms = start.elapsed().as_secs_f64() * 1000.0, step, "step");
}

/// A writing call: the caller's statements in one transaction with who and why, the server's work after
/// it, and the answer.
pub fn call(s: &Session, c: &Call, mark: &Mark) -> Result<Answer, Error> {
    let start = std::time::Instant::now();
    let done = writing(s, c, mark);
    let snapshot_id = done.as_ref().ok().and_then(|a| a.snapshot_id);
    log(
        "write",
        &c.actor,
        c.statements.len(),
        start,
        done.as_ref().err(),
        snapshot_id,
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
    /// `init`: the statements the engine starts with, run once; they attach the lake `AS lake`
    /// (`glossdb_engine::start`).
    pub fn open(init: &str, limits: Limits) -> Result<Lake, Error> {
        let mark = std::sync::Arc::new(Mark::new(1000));
        Ok(Lake {
            db: open(init, limits, &mark)?,
            mark,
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
