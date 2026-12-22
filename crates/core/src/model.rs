//! The server's model beside the lake (`gloss_model`: who depends on whom, the columns of views, which column is made
//! from which), brought up to the lake's definitions. SQL says what moved and what it reaches (`model/sync.sql`);
//! each view it reaches is read here, on connections beside the call's, side by side: its columns from the engine, and
//! its lineage from the engine's plan of its text over the stand-ins (`gloss_shape`, `model/open.sql`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use glossdb_engine::{Asked, Code, Error, Found, Session};
use moka::policy::EvictionPolicy;
use moka::sync::Cache;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{Run, note, or_rolled_back, plan};

#[derive(Deserialize)]
struct Moved {
    snapshot_id: i64,
    at: i64,
}

/// A name as SQL takes it.
fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// How many results of checks are kept: beyond it the least recently read ones go.
const KEPT: u64 = 10_000;

/// Serves the result of a check to SQL: `gloss_check(schema, check, snapshot_id)`, which `gloss.checks` and
/// `gloss.contract` call. A check read at a snapshot reads its definition and its rows as of that snapshot, so its
/// result does not change and is kept under the check and the snapshot, in memory and not in the lake. Nothing
/// is invalidated: a new snapshot is a new key. The checks of a batch that have no result yet run side by side.
/// A check that reads a file is the exception: a file has no snapshot, so a load runs the check through this
/// function once and records the result in the lake (plan/delivery.sql).
/// `deadline`: that of a call. A check that is stopped then has no result; what ran until then is kept for the
/// next read.
pub fn serve_checks(s: &Session, deadline: Duration) -> Result<(), Error> {
    #[derive(Deserialize)]
    struct Counted {
        value: i64,
    }
    let kept: Cache<Asked, Found> = Cache::builder()
        .max_capacity(KEPT)
        .eviction_policy(EvictionPolicy::lru())
        .build();
    s.function("gloss_check", deadline, move |beside, asked| {
        // the kept results are taken first: one that is evicted while the others run is still answered
        let mut found = HashMap::new();
        let mut due = Vec::new();
        for a in asked.iter().collect::<HashSet<_>>() {
            if let Some(hit) = kept.get(a) {
                found.insert(a, hit);
            } else {
                due.push(a);
            }
        }
        if !due.is_empty() {
            let ran = side_by_side(&beside()?, "lake", &due, |s, a| {
                // the transaction keeps its snapshot, whatever is committed beside it
                s.run("BEGIN TRANSACTION READ ONLY", &[])?;
                let counted = (|| {
                    s.run("SET VARIABLE gloss_in_check = true", &[])?;
                    let now = "SELECT id::BIGINT AS value FROM lake.current_snapshot()";
                    // At the current snapshot the check is read as it is: it may read the server's model and the
                    // engine's catalog, which have no earlier state. At an earlier snapshot the engine reads it with
                    // AT, and rejects a check that reads either of them.
                    let at = match s.one::<Counted>(now, &[])?.value == a.snapshot_id {
                        true => String::new(),
                        false => format!(" AT (VERSION => {})", a.snapshot_id),
                    };
                    let run = format!(
                        "SELECT count(*) AS value FROM {}.\"_checks\".{}{at}",
                        ident(&a.schema_name),
                        ident(&a.check_name),
                    );
                    s.one::<Counted>(&run, &[])
                })();
                s.run("ROLLBACK", &[])?;
                Ok(counted)
            })?;
            let mut stopped = None;
            for (a, counted) in due.into_iter().zip(ran) {
                match counted {
                    // stopped is not a result of the check: the read fails, and the next one runs the check again
                    Err(e) if e.code == Code::Busy => stopped = Some(e),
                    counted => {
                        let result = Found {
                            rows_found: counted.as_ref().ok().map(|c| c.value),
                            error: counted.err().map(|e| e.message),
                        };
                        kept.insert(a.clone(), result.clone());
                        found.insert(a, result);
                    }
                }
            }
            if let Some(stopped) = stopped {
                return Err(stopped);
            }
        }
        let none = || Found {
            rows_found: None,
            error: None,
        };
        Ok((asked.iter())
            .map(|a| found.get(a).cloned().unwrap_or_else(none))
            .collect())
    })
}

/// A table, view or macro whose definition may have changed, by its place in the list `model_again`.
#[derive(Deserialize)]
struct Thing {
    place: usize,
    name: String,
    stands_as: String,
    /// None: it is gone.
    kind: Option<String>,
    /// What a view's text can read (gloss._lib.inputs). None: it names no table.
    inputs: Option<Inputs>,
    /// A view's text, where it can name something of the lake; the statement that makes a macro.
    query: Option<String>,
}
#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Inputs {
    /// Something of the lake: a table with its schema, a macro, a table looked up by a string.
    Lake,
    /// Only tables without a schema: a file, a CTE.
    Local,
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
    scans: BTreeSet<Vec<String>>,
    lineage: plan::Lineage,
    /// Why the plan was not followed.
    issue: Option<String>,
    /// Each column the view names that is gone, with its table.
    gone: Vec<[String; 2]>,
}

/// Brings the model up to the lake, where the lake's definitions moved since it was last done: when the lake is opened,
/// which fills it, and after each commit of a writing call, before the server reads on. The engine lets one transaction
/// write one database: the model is written in one of its own, which a reader sees whole or not at all; the
/// stand-ins are the server's alone. A lake changed from outside this process is not looked for.
pub fn sync(s: &Session) -> Result<(), Error> {
    let Some(moved) = s.read::<Moved>(sql!("model/moved"), &[])?.pop() else {
        return Ok(());
    };
    let t = std::time::Instant::now();
    s.set("model_at", &moved.at)?;
    s.set("model_to", &moved.snapshot_id)?;
    s.run("BEGIN", &[])?;
    let done = s.script(sql!("model/sync")).and_then(|()| read_again(s));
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
        let mut read = Read {
            place: thing.place,
            ..Read::default()
        };
        if is_view(thing) {
            read.columns = columns.clone().unwrap_or_default();
            if let Some(query) = &thing.query {
                lineage(s, query, thing.inputs, &mut read)?;
            }
        }
        Ok(read)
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
            format!("A thread that works beside the call failed: {why}"),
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
        .map(|Column(name, kind)| format!("{} {kind}", ident(name)))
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
fn lineage(s: &Session, query: &str, inputs: Option<Inputs>, read: &mut Read) -> Result<(), Error> {
    let mut plan = planned(s, query)?;
    if plan.refused() {
        s.run("USE lake", &[])?;
        plan = planned(s, query)?;
        s.run("USE gloss_shape", &[])?;
    }
    // the engine accepts a view over a file and writes no plan of it: where the text names nothing of the lake, its
    // columns end at the view
    if inputs == Some(Inputs::Local)
        && !read.columns.is_empty()
        && plan.error.is_some()
        && !plan.refused()
    {
        return Ok(());
    }
    match plan::read(&plan.plan, read.columns.len(), &mut read.scans) {
        Ok(lineage) => read.lineage = lineage,
        Err(reason) => read.issue = Some(reason),
    }
    Ok(())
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
