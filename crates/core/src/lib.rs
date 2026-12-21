//! The core: a call that writes with who and why, or reads; the server's work after a writing call; the
//! answer. The SQL is in `sql/`; this puts the files in order and says what an error means.

#![warn(clippy::unwrap_used)]

use serde::Deserialize;

use glossdb_engine::{Code, Db, Error, Limits, Own, Row, Session};
use serde_json::value::RawValue;

macro_rules! sql {
    ($file:literal) => {
        include_str!(concat!("../sql/", $file, ".sql"))
    };
}

mod model;
mod plan;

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
            memory: sql!("model/open"),
            ready: &|s| {
                model::sync(s, &mark.model)?;
                model::check_all(s)
            },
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

/// What a caller reads after the engine's words on a name without its schema.
const INCOMPLETE: &str = "A view must schema-qualify the lake objects it reads, as <schema>.<name>. DuckDB resolves an \
unqualified name by the objects that exist at that moment, so the view reads a different object after an object with that \
name is created. The call committed nothing.";

/// What a caller reads after the name of a macro that has the name of a function of the engine.
const TAKEN: &str = "is the name of a DuckDB function. A macro with this name would change the result of the views in \
the same schema that call the function. The call committed nothing. Give the macro another name and send the call again.";

#[derive(Deserialize)]
struct Printed {
    query: String,
}

/// What a statement that creates something makes, as far as the server acts on it.
#[derive(Deserialize)]
struct Made {
    kind: String,
    name: String,
    /// A view's query, as the tree of the engine's parser.
    query: Option<String>,
    taken: bool,
}

/// What the server does for a statement the engine has just run, in the same transaction. A new source or
/// contract gets its part for the metadata about it, so the statements after this one may write there. A view's query
/// is bound once more by itself: the engine looks for a name without a schema beside the view it creates, and beside
/// nothing else, so here it does not find it. It also finds here that the view reads itself, which the creation lets
/// pass. A macro's names it looks for like that itself.
fn at_the_door(s: &Session, made: &Made) -> Result<(), Error> {
    match (made.kind.as_str(), &made.query) {
        ("schema", _) => {
            s.set("schema_name", &made.name.as_str())?;
            s.run(sql!("metadata/named"), &[])?;
            generated(s, sql!("metadata/parts")).map(|_| ())
        }
        ("view", Some(query)) => {
            // The engine prints no tree deeper than 256 (a sum of over 100 terms), and an error here would end the call's
            // transaction. A short name in such a view shows where its lineage is read.
            let print = "SELECT json_deserialize_sql($1::JSON) AS query";
            let Ok(text) = s.beside()?.one::<Printed>(print, &[query]) else {
                return Ok(());
            };
            let bound = s.run(&format!("DESCRIBE {}", text.query), &[]);
            bound.map(|_| ()).map_err(|mut e| {
                // a name that is not found; a view that reads itself is found here too, and the engine says so
                if e.engine.as_deref() == Some("DatabaseCatalog") {
                    e.message = format!("{}\n{INCOMPLETE}", e.message);
                }
                e
            })
        }
        _ if made.taken => Err(Error::new(
            Code::Statement,
            format!("{} {TAKEN}", made.name),
        )),
        _ => Ok(()),
    }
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
    /// What the server could not do after the call: a load the engine stopped or that had nothing to read, a row view
    /// it refused.
    pub failed_after_call: Vec<Row>,
    /// Milliseconds: the caller's transaction, and the server's work after it with the answer.
    pub ms: (f64, f64),
}
#[derive(Debug, Default)]
pub struct State {
    /// Each table the server filled after the call: the rows that came, went and changed (DuckLake's change
    /// feed), the columns of the changed rows, and the read that sets what came against what stood. A removed and
    /// an added row with the same stated key are one changed row.
    pub load_changed: Vec<Row>,
    /// Each table and output the call touched, a load's tables among them: its rows now and how many filters
    /// are stated on it, or the engine's error when it cannot be read to the end.
    pub tables: Vec<Row>,
    /// Each check the call created, replaced or whose tables it touched: the rows it finds, or the engine's error.
    pub checks: Vec<Row>,
    /// Per table the call touched and stated filter: the rows that break it.
    pub rules_violated: Vec<Row>,
    /// A fact on what the call touched, the schema itself among it, whose property or value the vocabulary does not know.
    pub metadata_invalid: Vec<Row>,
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
    /// The check the read is about: the server keeps its result.
    check_schema: Option<String>,
    check_name: Option<String>,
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
        // asked before the statement runs, while what it makes is not there yet; the engine's own error comes first
        let made = match statement.creates {
            true => s
                .read::<Made>(sql!("metadata/made"), &[&statement.text])
                .map_err(at)?,
            false => Vec::new(),
        };
        rows.push(s.run(&statement.text, &[]).map_err(at)?);
        for made in &made {
            at_the_door(s, made).map_err(at)?;
        }
        // inside our transaction the engine accepts only an end of it
        if statement.transaction {
            begin(s, &c.actor, &c.reason, &c.id)?;
        }
    }
    s.run("COMMIT", &[])?;
    Ok(rows)
}

/// A reading call: the caller's statements in a read-only transaction, without who and why. The engine itself
/// stops a write to the lake in it. Nothing is committed and the server does nothing after it. `run`: one
/// statement and the form its rows are taken in.
fn reading<T>(
    s: &Session,
    statements: &[Statement],
    mut run: impl FnMut(&str) -> Result<T, Error>,
) -> Result<Vec<T>, Error> {
    s.run("BEGIN TRANSACTION READ ONLY", &[])?;
    let mut results = Vec::new();
    for (i, statement) in statements.iter().enumerate() {
        match run(&statement.text) {
            Ok(rows) => results.push(rows),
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
    Ok(results)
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
    model::sync(s, &mark.model)?;
    s.set("since", &since)?;
    let mut state = State::default();
    let worked = work(s, mark)?;
    // a question the call asked about nothing that is there: nothing else is read for a question
    for read in s.read::<Run>(sql!("answer/asked"), &[])? {
        state.metadata_invalid.extend(s.rows(&read.run, &[])?);
    }
    if !worked {
        return Ok((state, Vec::new()));
    }
    note(t, "after: the server's work");
    let row = |pairs: Vec<(&str, serde_json::Value)>| -> Row {
        pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
    };
    let t = std::time::Instant::now();
    let reads = s.read::<Fresh>(sql!("answer/state"), &[])?;
    note(t, "answer: which reads give the state");
    let mut checked: Vec<model::Checked> = Vec::new();
    for f in reads {
        let t = std::time::Instant::now();
        let name = serde_json::Value::from(f.name.clone());
        // a read the engine cannot run is part of the state, with the engine's words
        let read = s
            .rows(&f.run, &[])
            .map_err(|e| serde_json::Value::from(e.message));
        let got = |r: &Row, k: &str| r.get(k).cloned().unwrap_or_default();
        // the result of a check: the rows it found when it ran, or the engine's words. The first read of a check counts.
        if let (Some(schema_name), Some(object_name)) = (&f.check_schema, &f.check_name)
            && !checked
                .iter()
                .any(|c| (&c.schema_name, &c.object_name) == (schema_name, object_name))
        {
            let outcome = match &read {
                Ok(rows) if f.list == "checks" => {
                    Some((rows.first().and_then(|r| got(r, "value").as_i64()), None))
                }
                Ok(_) => None,
                Err(e) => Some((None, e.as_str().map(str::to_string))),
            };
            if let Some((rows_found, error)) = outcome {
                checked.push(model::Checked {
                    schema_name: schema_name.clone(),
                    object_name: object_name.clone(),
                    rows_found,
                    error,
                });
            }
        }
        match (f.list.as_str(), read) {
            ("tables", Ok(rows)) => state.tables.push(row(std::iter::once(("table", name))
                .chain(rows.iter().filter_map(|r| {
                    let value = got(r, "value");
                    match got(r, "measure").as_str() {
                        Some("rows") => Some(("rows", value)),
                        Some("rules_defined") => Some(("rules_defined", value)),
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
                let added = count("rows_added");
                let mut entry = vec![
                    ("table", name),
                    ("rows_added", added.clone()),
                    ("rows_removed", count("rows_removed")),
                    ("rows_changed", count("rows_changed")),
                ];
                if !columns.is_empty() {
                    entry.push(("columns_changed", columns.into()));
                }
                // the lines the reader left out, where it kept them
                if count("rows_rejected") != 0 {
                    entry.push(("rows_rejected", count("rows_rejected")));
                }
                // what came against what stood is a read of its own, where rows came or changed
                if (added != 0 || count("rows_changed") != 0)
                    && let Some(query) = rows
                        .iter()
                        .find(|r| got(r, "measure").as_str() == Some("query"))
                {
                    entry.push(("query", got(query, "note")));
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
            ("rules_violated", Ok(rows)) => state.rules_violated.extend(rows.iter().map(|r| {
                row(vec![
                    ("table", name.clone()),
                    ("rule", got(r, "measure")),
                    ("rows", got(r, "value")),
                    ("leaves_out", got(r, "leaves_out")),
                ])
            })),
            ("rules_violated", Err(e)) => state
                .rules_violated
                .push(row(vec![("table", name), ("error", e)])),
            ("metadata_invalid", Ok(rows)) => state.metadata_invalid.extend(rows.iter().map(|r| {
                row(vec![
                    ("object", got(r, "object")),
                    ("problem", got(r, "measure")),
                ])
            })),
            ("views_broken", Err(e)) => state
                .views_broken
                .push(row(vec![("view", name), ("error", e)])),
            _ => {}
        }
        note(t, &f.run);
    }
    model::checked(s, &checked)?;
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
    // a delivery is taken whole: where one table of a source or an output is refused, none of its tables moves
    let one_delivery = |a: &Step, b: &Step| a.schema_name == b.schema_name;
    let mut wrote = each_or_its_refusal(s, &builds, &mut refused, &one_delivery, &|build| {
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
    model::sync(s, &mark.model)?;
    let views = s.read::<Step>(sql!("plan/row_views"), &[])?;
    wrote += each_or_its_refusal(s, &views, &mut refused, &|_, _| false, &|view| {
        s.run(&view.run, &[])
    })?;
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
    store_outcomes(s, "Record row views that no longer fail", &over)?;
    let refused: Vec<_> = refused
        .into_iter()
        .map(|(step, words)| (step, Some(words)))
        .collect();
    store_outcomes(s, "Record failed loads and row views", &refused)?;
    if !builds.is_empty() || !views.is_empty() {
        model::sync(s, &mark.model)?;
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
/// after it: a step runs twice at most. `together` says which steps stand or fall with one another: with the
/// refused step go those, before it and after it, and none of them is committed. What was refused is added to
/// `refused`, with the engine's words or with the step that took it along.
fn each_or_its_refusal<'a>(
    s: &Session,
    steps: &'a [Step],
    refused: &mut Vec<(&'a Step, String)>,
    together: &dyn Fn(&Step, &Step) -> bool,
    run: &dyn Fn(&Step) -> Result<usize, Error>,
) -> Result<usize, Error> {
    let mut wrote = 0;
    let mut rest: Vec<&Step> = steps.iter().collect();
    while !rest.is_empty() {
        let (rows, stopped) = up_to_a_refusal(s, &rest, together, run)?;
        wrote += rows;
        let Some((at, e)) = stopped else { break };
        let stopped = rest[at];
        refused.push((
            stopped,
            format!("{}: {}", e.engine.unwrap_or_default(), e.message),
        ));
        for (_, with) in rest
            .iter()
            .enumerate()
            .filter(|(i, step)| *i != at && together(step, stopped))
        {
            refused.push((
                with,
                "Not loaded: the load of another table of this delivery failed. A delivery is loaded as a unit."
                    .to_string(),
            ));
        }
        rest = rest[at + 1..]
            .iter()
            .filter(|step| !together(step, stopped))
            .copied()
            .collect();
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

/// The steps up to the first one the engine refuses, committed without those that go with it: the rows they wrote,
/// and which was refused, why.
fn up_to_a_refusal(
    s: &Session,
    steps: &[&Step],
    together: &dyn Fn(&Step, &Step) -> bool,
    run: &dyn Fn(&Step) -> Result<usize, Error>,
) -> Result<(usize, Option<(usize, Error)>), Error> {
    let mut stopped: Option<(usize, Error)> = None;
    loop {
        let before = stopped.as_ref().map_or(steps.len(), |(at, _)| *at);
        let left: Vec<(usize, &Step)> = steps[..before]
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, step)| {
                stopped
                    .as_ref()
                    .is_none_or(|(at, _)| !together(step, steps[*at]))
            })
            .collect();
        if left.is_empty() {
            return Ok((0, stopped));
        }
        begin(s, "server", "Load tables and write row views", "")?;
        let mut wrote = 0;
        let mut refusal = None;
        for (at, step) in left {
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
fn read<T>(
    s: &Session,
    statements: &[Statement],
    run: impl FnMut(&str) -> Result<T, Error>,
) -> Result<Vec<T>, Error> {
    let start = std::time::Instant::now();
    let done = reading(s, statements, run);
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
        self.db
            .read(caller, move |s| {
                read(s, &statements, |sql| s.rows(sql, &[]))
            })
            .await
    }

    /// As `read`, for a caller: the rows as the text that is sent. A result that is too big is an error.
    pub async fn read_for_caller(
        &self,
        caller: glossdb_engine::Caller,
        statements: &str,
    ) -> Result<Vec<Vec<Box<RawValue>>>, Error> {
        let statements = statements_of(&self.db, statements)?;
        let mut room = self.db.limits.answer_chars;
        self.db
            .read(caller, move |s| {
                read(s, &statements, |sql| s.texts(sql, &mut room))
            })
            .await
    }

    /// Take on no further call and wait for those that run.
    pub async fn close(&self) {
        self.db.close().await;
    }
}
