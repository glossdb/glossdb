//! The server's model beside the lake (`gloss_model`: who depends on whom, the columns of views, which column is made
//! from which), brought up to the lake's definitions. SQL says what moved and what it reaches (`model/sync.sql`);
//! each view it reaches is read here, on connections beside the call's, side by side: its columns from the engine, and
//! its lineage from the engine's plan of its text over the stand-ins (`gloss_shape`, `model/open.sql`).

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use glossdb_engine::{Code, Error, Session};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{Run, note, or_rolled_back, plan};

#[derive(Deserialize)]
struct Moved {
    snapshot_id: i64,
    at: i64,
}

/// The result of one run of a check by the server: the rows it found, or the DuckDB error.
#[derive(Serialize)]
pub struct Checked {
    pub schema_name: String,
    pub object_name: String,
    pub rows_found: Option<i64>,
    pub error: Option<String>,
}

/// Keeps the results of the checks the server ran, each in place of its earlier result. They are in the model and
/// not in the lake: a read of the contract or of `gloss.checks` returns them without running a check.
pub fn checked(s: &Session, results: &[Checked]) -> Result<(), Error> {
    if results.is_empty() {
        return Ok(());
    }
    s.set("checked", &json!(results).to_string().as_str())?;
    s.run("BEGIN", &[])?;
    or_rolled_back(s, s.script(sql!("model/checked")))?;
    s.run("COMMIT", &[]).map(|_| ())
}

/// Runs every check of the lake and keeps its result: when the lake is opened, because the model starts empty.
pub fn check_all(s: &Session) -> Result<(), Error> {
    #[derive(Deserialize)]
    struct Check {
        schema_name: String,
        object_name: String,
        run: String,
    }
    #[derive(Deserialize)]
    struct Found {
        value: i64,
    }
    let t = std::time::Instant::now();
    let checks = s.read::<Check>(sql!("model/checks"), &[])?;
    let results = side_by_side(s, "lake", &checks, |s, c| {
        let found = s.one::<Found>(&c.run, &[]);
        Ok(Checked {
            schema_name: c.schema_name.clone(),
            object_name: c.object_name.clone(),
            rows_found: found.as_ref().ok().map(|f| f.value),
            error: found.err().map(|e| e.message),
        })
    })?;
    checked(s, &results)?;
    note(t, "-- every check, run once");
    Ok(())
}

/// A table, view or macro whose definition may have changed, by its place in the list `model_again`.
#[derive(Deserialize)]
struct Thing {
    place: usize,
    name: String,
    stands_as: String,
    /// None: it is gone.
    kind: Option<String>,
    /// A view's text, where it can name something of the lake; the statement that makes a macro.
    query: Option<String>,
}
impl Thing {
    fn is_macro(&self) -> bool {
        self.stands_as.ends_with("macro")
    }
}

#[derive(Deserialize, Serialize, Clone)]
struct Column(String, String);

/// What was read of a thing, as `model/fill.sql` takes it.
#[derive(Serialize, Default)]
struct Read {
    place: usize,
    columns: Vec<Column>,
    edges: Vec<Edge>,
    /// Each column the view names that is gone, with its table.
    gone: Vec<[String; 2]>,
}
#[derive(Serialize)]
struct Edge {
    /// The view's column, from 1. None: the rows.
    position: Option<usize>,
    basis: &'static str,
    needs: Vec<String>,
    in_column: Option<String>,
}

/// Brings the model up to the lake, where the lake's definitions moved since it was last done: when the lake is opened,
/// which fills it, and after each commit of a writing call, before the server reads on. The engine lets one transaction
/// write one database: the model is written in one of its own, which a reader sees whole or not at all; the
/// stand-ins are the server's alone. A lake changed from outside this process is not looked for.
pub fn sync(s: &Session, one_at_a_time: &Mutex<()>) -> Result<(), Error> {
    let _held = one_at_a_time.lock().unwrap_or_else(|e| e.into_inner());
    let Some(moved) = s.read::<Moved>(sql!("model/moved"), &[])?.pop() else {
        return Ok(());
    };
    let t = std::time::Instant::now();
    s.set("model_at", &moved.at)?;
    s.set("model_to", &moved.snapshot_id)?;
    s.run("BEGIN", &[])?;
    let done = s
        .script(sql!("model/sync"))
        .and_then(|()| read_again(s))
        .and_then(|()| super::generated(s, sql!("model/questions")).map(|_| ()));
    or_rolled_back(s, done)?;
    s.run("COMMIT", &[])?;
    note(t, "-- the model, brought up to the lake");
    Ok(())
}

fn read_again(s: &Session) -> Result<(), Error> {
    let things = s.read::<Thing>(sql!("model/again"), &[])?;
    let t = std::time::Instant::now();
    let shape = s.beside()?;
    shape.run("USE gloss_shape", &[])?;
    for schema in s.read::<Run>(sql!("model/schemas"), &[])? {
        shape.run(&schema.run, &[])?;
    }
    let (macros, tables): (Vec<_>, Vec<_>) = things.iter().partition(|t| t.is_macro());
    let columns = side_by_side(s, "lake", &tables, stand_in)?;
    note(
        t,
        "-- -- the columns, and a stand-in for each table and view",
    );
    let t = std::time::Instant::now();
    for thing in &macros {
        let kind = match thing.stands_as.as_str() {
            "table macro" => "MACRO TABLE",
            _ => "MACRO",
        };
        shape.run(&format!("DROP {kind} IF EXISTS {}", thing.name), &[])?;
    }
    let macros: Vec<_> = macros.iter().filter_map(|m| m.query.as_deref()).collect();
    let left_out = stand_in_macros(&shape, macros);
    note(t, "-- -- a stand-in for each macro");
    let t = std::time::Instant::now();
    let found: Vec<_> = tables.into_iter().zip(columns).collect();
    let mut read = side_by_side(s, "gloss_shape", &found, |s, (thing, columns)| {
        Ok(Read {
            place: thing.place,
            columns: columns
                .clone()
                .filter(|_| is_view(thing))
                .unwrap_or_default(),
            // where the engine does not accept the view, its words are why it is not followed
            edges: match &thing.query {
                Some(query) => lineage(s, query, columns.as_ref().map_or(0, Vec::len))?,
                None => Vec::new(),
            },
            gone: Vec::new(),
        })
    })?;
    note(t, "-- -- the plans");
    let broken: Vec<_> = found
        .iter()
        .filter(|(thing, columns)| is_view(thing) && columns.is_none())
        .filter_map(|(thing, _)| Some((thing.place, thing.query.as_deref()?)))
        .collect();
    if !broken.is_empty() {
        let t = std::time::Instant::now();
        for (place, gone) in names_gone(s, &shape, &broken, left_out)? {
            if let Some(read) = read.iter_mut().find(|r| r.place == place) {
                read.gone.push(gone);
            }
        }
        note(t, "-- -- the columns that are gone");
    }
    s.set("model_read", &json!(read).to_string().as_str())?;
    s.script(sql!("model/fill"))
}

fn is_view(thing: &Thing) -> bool {
    thing.kind.as_deref() == Some("view")
}

/// `work` for each item, on connections of their own with `database` as theirs, and on threads whose stack holds what
/// the reading of a deep plan needs. The answers are in the order of the items.
fn side_by_side<I: Sync, O: Send>(
    s: &Session,
    database: &str,
    items: &[I],
    work: impl Fn(&Session, &I) -> Result<O, Error> + Sync,
) -> Result<Vec<O>, Error> {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let next = AtomicUsize::new(0);
    let worker = |own: Session| -> Result<Vec<(usize, O)>, Error> {
        own.run(&format!("USE {database}"), &[])?;
        let mut done = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(at) else {
                return Ok(done);
            };
            done.push((at, work(&own, item)?));
        }
    };
    let failed = |why: &str| {
        Error::new(
            Code::Internal,
            format!("A thread that reads view definitions failed: {why}"),
        )
    };
    let mut done = std::thread::scope(|scope| {
        let mut running = Vec::new();
        for _ in 0..threads.min(items.len().div_ceil(8)) {
            let (own, worker) = (s.beside()?, &worker);
            let thread = std::thread::Builder::new().stack_size(64 << 20);
            let started = thread.spawn_scoped(scope, move || worker(own));
            running.push(started.map_err(|e| failed(&e.to_string()))?);
        }
        let mut done = Vec::new();
        for thread in running {
            done.extend(thread.join().map_err(|_| failed("it panicked"))??);
        }
        Ok::<_, Error>(done)
    })?;
    done.sort_by_key(|(at, _)| *at);
    Ok(done.into_iter().map(|(_, answer)| answer).collect())
}

/// The columns of a table or view as the engine gives them, and an empty table with them in its place. None: it is gone,
/// or the engine does not accept it.
fn stand_in(s: &Session, thing: &&Thing) -> Result<Option<Vec<Column>>, Error> {
    #[derive(Deserialize)]
    struct Described {
        column_name: String,
        column_type: String,
    }
    let name = &thing.name;
    s.run(&format!("DROP TABLE IF EXISTS gloss_shape.{name}"), &[])?;
    if thing.kind.is_none() {
        return Ok(None);
    }
    let Ok(columns) = s.read::<Described>(&format!("DESCRIBE FROM lake.{name}"), &[]) else {
        return Ok(None);
    };
    let columns: Vec<_> = columns
        .into_iter()
        .map(|c| Column(c.column_name, c.column_type))
        .collect();
    let list: Vec<_> = columns
        .iter()
        .map(|Column(name, kind)| format!("\"{}\" {kind}", name.replace('"', "\"\"")))
        .collect();
    s.run(
        &format!("CREATE TABLE gloss_shape.{name} ({})", list.join(", ")),
        &[],
    )?;
    Ok(Some(columns))
}

/// The macros, each after those it calls: what the engine does not take yet is tried again until none more goes in. Those
/// it does not take name something that is gone.
fn stand_in_macros<'a>(shape: &Session, mut left: Vec<&'a str>) -> Vec<&'a str> {
    loop {
        let before = left.len();
        left.retain(|make| shape.run(make, &[]).is_err());
        if left.len() == before {
            return left;
        }
    }
}

#[derive(Deserialize)]
struct Plan {
    plan: String,
    /// What the engine calls its error where it gives no plan.
    error: Option<String>,
}
impl Plan {
    /// The engine does not accept the query: something it names is not there. With another error it accepts the query and
    /// has no way to write its plan: it reads a file.
    fn refused(&self) -> bool {
        matches!(self.error.as_deref(), Some("binder" | "catalog"))
    }
}
fn planned(s: &Session, query: &str) -> Result<Plan, Error> {
    s.one(
        "SELECT p::VARCHAR AS plan, p->>'error_type' AS error FROM (SELECT json_serialize_plan($1)::JSON AS p)",
        &[&query],
    )
}

/// The lineage of a view's text, over the stand-ins. A stand-in has the columns and not what DuckLake gives each row beside them
/// (`snapshot_id`): a text that names one is planned on the lake itself.
fn lineage(s: &Session, query: &str, columns: usize) -> Result<Vec<Edge>, Error> {
    let mut plan = planned(s, query)?;
    if plan.refused() {
        s.run("USE lake", &[])?;
        plan = planned(s, query)?;
        s.run("USE gloss_shape", &[])?;
    }
    let edge = |position, basis, needs, in_column| Edge {
        position,
        basis,
        needs,
        in_column,
    };
    let why = match plan::read(&plan.plan) {
        Ok(of) if of.columns.len() == columns => {
            let rows = of
                .rows
                .into_iter()
                .map(|s| edge(None, "rows", s.0, Some(s.1)));
            let mut edges: Vec<_> = rows.collect();
            for (at, sources) in of.columns.into_iter().enumerate() {
                if sources.is_empty() {
                    edges.push(edge(Some(at + 1), "value", Vec::new(), None));
                }
                let value = |s: plan::Source| edge(Some(at + 1), "value", s.0, Some(s.1));
                edges.extend(sources.into_iter().map(value));
            }
            return Ok(edges);
        }
        Ok(_) => "the plan has a different number of columns than the view".into(),
        Err(why) => why,
    };
    let basis = match plan.error {
        Some(_) if !plan.refused() => "no plan",
        _ => "not read",
    };
    Ok(vec![edge(None, basis, Vec::new(), Some(why))])
}

/// Which of the columns tables no longer have each of these views names. With all of them back in the stand-ins the
/// engine takes a view again; where it does not with one left out, the view names that one. A view it does not
/// take with all of them back is broken by something else. `macros`: those that name a column that is gone.
fn names_gone(
    s: &Session,
    shape: &Session,
    broken: &[(usize, &str)],
    macros: Vec<&str>,
) -> Result<Vec<(usize, [String; 2])>, Error> {
    #[derive(Deserialize)]
    struct Gone {
        name: String,
        column_name: String,
        had: String,
    }
    let gone = s.read::<Gone>(sql!("model/gone"), &[])?;
    let tables: BTreeSet<_> = gone.iter().map(|g| g.name.as_str()).collect();
    // the stand-ins with the columns that are gone, but for the one left out
    let with = |back: &dyn Fn(usize) -> bool| -> Result<(), Error> {
        for table in &tables {
            let had: String = gone
                .iter()
                .enumerate()
                .filter(|(at, g)| g.name == **table && back(*at))
                .map(|(_, g)| format!(", ({})", g.had))
                .collect();
            let make = format!("CREATE OR REPLACE TABLE {table} AS FROM lake.{table}{had} LIMIT 0");
            shape.run(&make, &[])?;
        }
        Ok(())
    };
    let errors = || -> Result<Vec<Option<String>>, Error> {
        let error = |(_, query): &(usize, &str)| Ok(planned(shape, query)?.error);
        broken.iter().map(error).collect()
    };
    let find = || {
        with(&|_| true)?;
        stand_in_macros(shape, macros);
        let whole = errors()?;
        let mut named = Vec::new();
        for (out, g) in gone.iter().enumerate() {
            with(&|at| at != out)?;
            for (((place, _), whole), now) in broken.iter().zip(&whole).zip(errors()?) {
                if now.is_some() && now != *whole {
                    named.push((*place, [g.name.clone(), g.column_name.clone()]));
                }
            }
        }
        Ok(named)
    };
    let named = find();
    with(&|_| false)?;
    named
}
