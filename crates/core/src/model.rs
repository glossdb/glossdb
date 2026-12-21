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
        // Keep hits for the entire batch. A concurrent eviction while the misses run
        // must never turn an existing result into a null count without an error.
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
                let run = format!(
                    "SELECT count(*) AS value FROM {}.\"_checks\".{} AT (VERSION => {})",
                    ident(&a.schema_name),
                    ident(&a.check_name),
                    a.snapshot_id
                );
                Ok(s.one::<Counted>(&run, &[]))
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
        asked
            .iter()
            .map(|a| {
                found
                    .get(a)
                    .cloned()
                    .ok_or_else(|| Error::new(Code::Internal, "Missing check result"))
            })
            .collect()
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
    inputs: Option<Inputs>,
    /// A view's text or the statement that makes a macro.
    query: Option<String>,
}
/// What the parser can tell us before binding (gloss._lib.inputs).
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Inputs {
    Indirect,
    Named,
    Bare,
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
    #[serde(flatten)]
    analysis: Analysis,
    /// Each column the view names that is gone, with its table.
    gone: Vec<[String; 2]>,
}

#[derive(Serialize, Default)]
struct Analysis {
    scans: BTreeSet<Vec<String>>,
    edges: Vec<Edge>,
    issue: Option<Issue>,
}

#[derive(Serialize)]
struct Issue {
    state: Resolution,
    reason: String,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Resolution {
    Broken,  // DuckDB could not bind the view.
    Partial, // The scans are known but column analysis failed.
    Unknown, // No usable plan. The parser may still know some inputs.
}

#[derive(Serialize)]
struct Edge {
    /// The view's column, from 1. None means the view's rows.
    position: Option<usize>,
    needs: Vec<String>,
    in_column: Option<String>,
}

impl Edge {
    fn input(position: Option<usize>, (needs, port): plan::Source) -> Self {
        let in_column = match port {
            plan::Port::Rows => None,
            plan::Port::Column(name) => Some(name),
        };
        Self {
            position,
            needs,
            in_column,
        }
    }
}

/// Pin the definition version of both databases in this read transaction. A writer can be between
/// committing the DDL and publishing its model. Row-only commits need no new model.
pub fn ensure_current(s: &Session) -> Result<(), Error> {
    if s.read::<Moved>(sql!("model/moved"), &[])?.is_empty() {
        Ok(())
    } else {
        Err(Error::new(
            Code::Busy,
            "The dependency model is being updated. Retry the read.",
        ))
    }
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
        Ok(Read {
            place: thing.place,
            columns: columns
                .clone()
                .filter(|_| is_view(thing))
                .unwrap_or_default(),
            // where the engine does not accept the view, its words are why it is not followed
            analysis: match (&thing.query, thing.inputs) {
                (Some(query), inputs) if inputs.is_some() || columns.is_none() => {
                    lineage(s, query, columns.as_ref().map(Vec::len), inputs)?
                }
                _ => Analysis::default(),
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
fn lineage(
    s: &Session,
    query: &str,
    columns: Option<usize>,
    inputs: Option<Inputs>,
) -> Result<Analysis, Error> {
    let mut plan = planned(s, query)?;
    if plan.refused() {
        s.run("USE lake", &[])?;
        plan = planned(s, query)?;
        s.run("USE gloss_shape", &[])?;
    }
    let mut result = Analysis::default();
    let analysis = match plan::read(&plan.plan) {
        Ok(analysis) => analysis,
        Err(reason) => {
            let state = match inputs {
                _ if columns.is_none() => Resolution::Broken,
                // DuckDB bound the view but could not serialize its file scan. A macro or
                // query_table can hide more inputs. A plain file or CTE is a local leaf.
                Some(Inputs::Bare) if plan.error.is_some() && !plan.refused() => return Ok(result),
                Some(Inputs::Named) => Resolution::Partial,
                _ => Resolution::Unknown,
            };
            result.issue = Some(Issue { state, reason });
            return Ok(result);
        }
    };
    result.scans = analysis.scans;
    match analysis.lineage {
        Ok(of) if Some(of.columns.len()) == columns => {
            result
                .edges
                .extend(of.rows.into_iter().map(|input| Edge::input(None, input)));
            for (at, sources) in of.columns.into_iter().enumerate() {
                let position = Some(at + 1);
                if sources.is_empty() {
                    result.edges.push(Edge {
                        position,
                        needs: Vec::new(),
                        in_column: None,
                    });
                }
                result.edges.extend(
                    sources
                        .into_iter()
                        .map(|input| Edge::input(position, input)),
                );
            }
        }
        other => {
            result.issue = Some(Issue {
                state: if columns.is_none() {
                    Resolution::Broken
                } else {
                    Resolution::Partial
                },
                reason: other.err().unwrap_or_else(|| {
                    "the plan has a different number of columns than the view".into()
                }),
            });
        }
    }
    Ok(result)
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
