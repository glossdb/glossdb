//! The stage "bring up to date": what the server keeps of a kept
//! query's result, made current in the call that changed something the
//! query reads. Tables first, in the order they read each other, then
//! measures, then checks.

use std::collections::{BTreeMap, BTreeSet};

use glossdb_engine::{Commit, LAKE, Session, quote_name, quote_text};

use crate::actor::Actor;

use crate::catalog::{self, Object};
use crate::kept::{Keeps, Kept};
use crate::ledger::{KEY, LEDGER, LOAD, TABLE};
use crate::lineage::{Graph, Reads};
use crate::refusal::{Refusal, refused};
use crate::subject::{Subject, tree_and_part};

/// The rows of a kept query as read in this call, before they are
/// compared with its table. It lives in the writing connection's
/// temporary schema and is replaced by the next.
const FRESH: &str = "temp.main.glossdb_fresh";

/// Two floating point numbers closer than this, relative to the larger,
/// are the same value: a sum does not come out the same twice.
const SAME: &str = "1e-9";

/// One check as run in a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// `schema.view`
    pub view: String,
    /// The rows that break the rule; none where the view could not run.
    pub broken_rows: Option<u64>,
    pub error: Option<String>,
    /// A few of the rows, as JSON.
    pub sample: Option<String>,
    /// How much a broken row matters, as the check states it.
    pub severity: Option<String>,
    /// Nobody tested the check: it is not one of the lake's own.
    pub untested: bool,
}

/// One table the server brought up to date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brought {
    /// `schema.table`
    pub table: String,
    /// The view whose rows it holds.
    pub view: String,
    pub created: bool,
    /// Every row was deleted and inserted: the view states no key, or
    /// the key's columns changed.
    pub whole: bool,
    pub deleted: u64,
    pub updated: u64,
    pub inserted: u64,
    /// For a load that stores what its reader rejects: the lines of the
    /// file left out, and a few of them as JSON.
    pub rejected: Option<u64>,
    pub rejected_sample: Option<String>,
    /// Columns that changed their type: the name, the type before and
    /// now and, where the table has a key, the values that differ once
    /// read in the new type.
    pub retyped: Vec<(String, String, String, Option<u64>)>,
}

/// What a call changed, as far as a kept query can depend on it.
#[derive(Debug, Default, Clone)]
pub struct Changed {
    /// Tables and views whose rows or shape changed.
    pub objects: BTreeSet<Subject>,
    /// Facts stated or withdrawn, by subject and key.
    pub facts: BTreeSet<(String, String)>,
    /// Views that were created, or whose query or comment changed.
    pub views: BTreeSet<Subject>,
    /// Loads a row of `gloss.load` asked for.
    pub asked: BTreeSet<Subject>,
}

/// A read's rows as text.
type Texts = Vec<Vec<Option<String>>>;

/// The first cell of a read.
fn first(rows: Texts) -> Option<String> {
    rows.into_iter().next()?.into_iter().next()?
}

/// The reads of the checks and measures of one write, each with its rows
/// or with the engine's error. They are taken twice: first each by
/// itself, where a failure ends nothing, and nothing is stored; then
/// inside the transaction that stores them, where a read taken before
/// is not run again.
#[derive(Default)]
pub struct Taken {
    known: BTreeMap<String, Result<Texts, String>>,
    storing: bool,
}

/// The code of the refusal after which the results are stored again: a
/// read failed inside the transaction and ended it. Its error is known
/// now and is its result.
const AGAIN: &str = "store_again";

/// A read of a check or measure that takes this long is logged, and so
/// is every so many reads: the progress of measuring a large lake.
const SLOW_READ_SECS: u64 = 5;
const PROGRESS_EVERY: usize = 100;

impl Taken {
    /// The rows of `sql`, or the engine's error as text.
    fn read(&mut self, session: &Session, sql: &str) -> Result<Result<Texts, String>, Refusal> {
        if let Some(known) = self.known.get(sql) {
            return Ok(known.clone());
        }
        let started = std::time::Instant::now();
        let read = session.texts(sql, &[]).map_err(|e| e.to_string());
        self.known.insert(sql.to_string(), read.clone());
        // a long measure of a large lake shows that it moves
        let took = started.elapsed();
        tracing::debug!(
            ms = took.as_millis() as u64,
            read = sql,
            "a check or measure"
        );
        if took.as_secs() >= SLOW_READ_SECS {
            tracing::info!(
                seconds = took.as_secs(),
                read = sql,
                "a check or measure took long"
            );
        }
        if self.known.len().is_multiple_of(PROGRESS_EVERY) {
            tracing::info!(reads = self.known.len(), "checks and measures taken so far");
        }
        match read {
            Err(e) if self.storing && session.run("SELECT 1").is_err() => Err(refused(
                AGAIN,
                format!("a read failed while the results were stored: {e}"),
            )),
            read => Ok(read),
        }
    }
}

impl Changed {
    fn reaches(&self, view: &Subject, reads: Option<&Reads>) -> bool {
        self.views.contains(view)
            || reads.is_some_and(|reads| {
                reads.unread
                    || reads.objects.iter().any(|o| self.objects.contains(o))
                    || reads.facts.iter().any(|f| self.facts.contains(f))
                    || (reads.any_fact && !self.facts.is_empty())
            })
    }
}

fn count(session: &Session, sql: &str) -> Result<u64, Refusal> {
    Ok(session
        .text(sql, &[])?
        .and_then(|n| n.parse().ok())
        .unwrap_or(0))
}

fn names(columns: &[String]) -> String {
    columns
        .iter()
        .map(|c| quote_name(c))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `a.<column>` and `b.<column>` hold another value.
fn differs(column: &str, kind: &str, a: &str, b: &str) -> String {
    let c = quote_name(column);
    if kind == "DOUBLE" || kind == "FLOAT" {
        format!(
            "({a}.{c} IS DISTINCT FROM {b}.{c} AND NOT ({a}.{c} IS NOT NULL AND {b}.{c} IS NOT NULL \
             AND abs({a}.{c} - {b}.{c}) <= {SAME} * greatest(abs({a}.{c}), abs({b}.{c}))))"
        )
    } else {
        format!("{a}.{c} IS DISTINCT FROM {b}.{c}")
    }
}

fn same_key(key: &[String], a: &str, b: &str) -> String {
    key.iter()
        .map(|k| format!("{a}.{0} IS NOT DISTINCT FROM {b}.{0}", quote_name(k)))
        .collect::<Vec<_>>()
        .join(" AND ")
}

fn failed(view: &Subject, table: &Subject, why: impl std::fmt::Display) -> Refusal {
    refused(
        "result_failed",
        format!(
            "{table} holds the rows of {view}, and after this call they cannot be brought up to \
             date: {why}. A kept table equals its query, so the call is not stored. Change the \
             view in the same call, or drop it."
        ),
    )
}

/// The table's columns made those of the fresh rows: columns added,
/// dropped, and of another type dropped and added. Answers whether a
/// column of the key was among them.
fn reshape(
    session: &Session,
    to: &str,
    fresh: &[(String, String)],
    held: &[(String, String)],
    key: &[String],
) -> Result<bool, Refusal> {
    let mut key_changed = false;
    let add = |name: &str, kind: &str| {
        session.run(&format!(
            "ALTER TABLE {to} ADD COLUMN {} {kind}",
            quote_name(name)
        ))
    };
    for (name, kind) in fresh {
        if !held.iter().any(|(n, _)| n == name) {
            add(name, kind)?;
            key_changed |= key.contains(name);
        }
    }
    for (name, kind) in held {
        let now = fresh.iter().find(|(n, _)| n == name).map(|(_, k)| k);
        if now == Some(kind) {
            continue;
        }
        session.run(&format!(
            "ALTER TABLE {to} DROP COLUMN {}",
            quote_name(name)
        ))?;
        if let Some(kind) = now {
            add(name, kind)?;
        }
        key_changed |= key.contains(name);
    }
    Ok(key_changed)
}

/// What a reader that stores its rejects left out while the fresh rows
/// were read: how many lines, and a few of them. None where no reader
/// stored any. The engine keeps them in temporary tables of the
/// connection, which are dropped here for the next load.
fn rejects(session: &Session) -> Result<(Option<u64>, Option<String>), Refusal> {
    let there = count(
        session,
        "SELECT count(*) FROM duckdb_tables() \
         WHERE database_name = 'temp' AND table_name = 'reject_errors'",
    )?;
    if there == 0 {
        return Ok((None, None));
    }
    let lines = count(
        session,
        "SELECT count(*) FROM (SELECT DISTINCT file_id, line FROM temp.main.reject_errors)",
    )?;
    let sample = session
        .text(
            "SELECT to_json(list(t))::VARCHAR FROM (SELECT line, column_name, error_type, csv_line[:200] AS csv_line \
             FROM temp.main.reject_errors ORDER BY line LIMIT 5) t",
            &[],
        )?
        .filter(|_| lines > 0);
    session.run("DROP TABLE IF EXISTS temp.main.reject_errors")?;
    session.run("DROP TABLE IF EXISTS temp.main.reject_scans")?;
    Ok((Some(lines), sample))
}

/// One kept table made equal to the rows its view returns now.
pub(crate) fn bring(
    session: &Session,
    view: &Subject,
    table: &Subject,
    key: &[String],
    exists: bool,
) -> Result<Brought, Refusal> {
    let (Some(from), Some(to)) = (view.from(), table.from()) else {
        return Err(failed(view, table, "one of them is no object of the lake"));
    };
    session
        .run(&format!(
            "CREATE OR REPLACE TEMP TABLE glossdb_fresh AS SELECT * FROM {from}"
        ))
        .map_err(|e| failed(view, table, e))?;
    let (rejected, rejected_sample) = rejects(session)?;
    let fresh = catalog::columns_in(session, "temp", "main", "glossdb_fresh")?;
    if let Some(missing) = key.iter().find(|k| !fresh.iter().any(|(n, _)| n == *k)) {
        return Err(refused(
            "unknown_key_column",
            format!("`{KEY}` on {view} names `{missing}`, and the view returns no such column"),
        ));
    }
    if !key.is_empty() {
        let twice = count(
            session,
            &format!(
                "SELECT (SELECT count(*) FROM {FRESH}) - \
                 (SELECT count(*) FROM (SELECT DISTINCT {} FROM {FRESH}))",
                names(key)
            ),
        )?;
        if twice > 0 {
            return Err(refused(
                "key_not_unique",
                format!(
                    "`{KEY}` on {view} is {key:?}, and {twice} of the rows the view returns \
                     share their key with another. A key tells the rows apart: name the columns \
                     that do, or leave `{KEY}` out and the table is written whole each time."
                ),
            ));
        }
    }
    let mut brought = Brought {
        table: table.to_string(),
        view: view.to_string(),
        created: !exists,
        whole: key.is_empty(),
        deleted: 0,
        updated: 0,
        inserted: 0,
        rejected,
        rejected_sample,
        retyped: Vec::new(),
    };
    let engine = |e| failed(view, table, e);
    if !exists {
        session
            .run(&format!("CREATE TABLE {to} AS SELECT * FROM {FRESH}"))
            .map_err(engine)?;
        brought.inserted = count(session, &format!("SELECT count(*) FROM {to}"))?;
        return Ok(brought);
    }
    let held = catalog::columns(session, table)?;
    let reshaped = fresh.iter().any(|c| !held.contains(c)) || held.len() != fresh.len();
    if reshaped {
        for (name, kind) in &fresh {
            let Some((_, was)) = held.iter().find(|(n, k)| n == name && k != kind) else {
                continue;
            };
            // the rows are matched on the key as the table holds it: a key
            // column that is new or of another type matches none, and a
            // statement that fails ends the transaction
            let matched = !key.is_empty()
                && key.iter().all(|k| {
                    fresh.iter().find(|(n, _)| n == k) == held.iter().find(|(n, _)| n == k)
                });
            let differ = if !matched {
                None
            } else {
                let c = quote_name(name);
                session
                    .text(
                        &format!(
                            "SELECT count(*) FROM {to} r JOIN {FRESH} f ON {} \
                             WHERE (r.{c} IS NULL) <> (f.{c} IS NULL) \
                             OR TRY_CAST(r.{c} AS {kind}) IS DISTINCT FROM f.{c}",
                            same_key(key, "f", "r")
                        ),
                        &[],
                    )
                    .ok()
                    .flatten()
                    .and_then(|n| n.parse().ok())
            };
            brought
                .retyped
                .push((name.clone(), was.clone(), kind.clone(), differ));
        }
        brought.whole |=
            reshape(session, &to, &fresh, &held, key).map_err(|e| failed(view, table, e))?;
    }
    let all: Vec<String> = fresh.iter().map(|(n, _)| n.clone()).collect();
    if brought.whole {
        let list = names(&all);
        let unequal = reshaped
            || count(
                session,
                &format!(
                    "SELECT count(*) FROM ((SELECT {list} FROM {to} EXCEPT ALL SELECT {list} FROM {FRESH}) \
                     UNION ALL (SELECT {list} FROM {FRESH} EXCEPT ALL SELECT {list} FROM {to}))"
                ),
            )? > 0;
        if unequal {
            brought.deleted = count(session, &format!("DELETE FROM {to}"))?;
            brought.inserted = count(
                session,
                &format!("INSERT INTO {to} BY NAME SELECT * FROM {FRESH}"),
            )?;
        }
        return Ok(brought);
    }
    let matched = same_key(key, "f", "r");
    brought.deleted = count(
        session,
        &format!(
            "DELETE FROM {to} AS r WHERE NOT EXISTS (SELECT 1 FROM {FRESH} f WHERE {matched})"
        ),
    )?;
    let values: Vec<&(String, String)> = fresh.iter().filter(|(n, _)| !key.contains(n)).collect();
    if !values.is_empty() {
        let set = values
            .iter()
            .map(|(n, _)| format!("{0} = f.{0}", quote_name(n)))
            .collect::<Vec<_>>()
            .join(", ");
        let any = values
            .iter()
            .map(|(n, k)| differs(n, k, "r", "f"))
            .collect::<Vec<_>>()
            .join(" OR ");
        brought.updated = count(
            session,
            &format!("UPDATE {to} AS r SET {set} FROM {FRESH} f WHERE {matched} AND ({any})"),
        )?;
    }
    brought.inserted = count(
        session,
        &format!(
            "INSERT INTO {to} BY NAME SELECT f.* FROM {FRESH} f \
             WHERE NOT EXISTS (SELECT 1 FROM {to} r WHERE {matched})"
        ),
    )?;
    Ok(brought)
}

/// The kept tables in the order they read each other.
fn ordered<'a>(kept: &'a [Kept], graph: &Graph) -> Result<Vec<&'a Kept>, Refusal> {
    let mut waiting: Vec<&Kept> = kept.iter().filter(|k| k.table().is_some()).collect();
    let mut order = Vec::new();
    while !waiting.is_empty() {
        let targets: BTreeSet<&Subject> = waiting.iter().filter_map(|k| k.table()).collect();
        let (ready, rest): (Vec<&Kept>, Vec<&Kept>) = waiting.iter().partition(|k| {
            graph.views.get(&k.view).is_none_or(|reads| {
                !reads
                    .objects
                    .iter()
                    .any(|o| targets.contains(o) && Some(o) != k.table())
            })
        });
        if ready.is_empty() {
            return Err(refused(
                "kept_in_a_circle",
                format!(
                    "these kept tables read each other in a circle, so none can be brought up \
                     to date first: {}",
                    rest.iter()
                        .filter_map(|k| k.table())
                        .map(Subject::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ));
        }
        order.extend(ready);
        waiting = rest;
    }
    Ok(order)
}

fn text(value: Option<&str>) -> String {
    value.map_or("NULL".to_string(), quote_text)
}

/// The types whose values add up.
const NUMERIC: &[&str] = &[
    "TINYINT",
    "SMALLINT",
    "INTEGER",
    "BIGINT",
    "HUGEINT",
    "UTINYINT",
    "USMALLINT",
    "UINTEGER",
    "UBIGINT",
    "UHUGEINT",
    "FLOAT",
    "DOUBLE",
    "DECIMAL",
];

/// One stored number, or why there is none.
#[derive(Debug, Clone)]
pub struct Measurement {
    subject: Subject,
    measure: String,
    part: String,
    value: Option<String>,
    error: Option<String>,
}

fn store_measurements(
    session: &Session,
    taken: &Taken,
    snapshot: i64,
    measured: &[Measurement],
) -> Result<(), Refusal> {
    if !taken.storing {
        return Ok(());
    }
    let rows: Vec<String> = measured
        .iter()
        .map(|m| {
            format!(
                "({}, {}, {}, {}, {}, {}, {}, {}, now(), {snapshot})",
                quote_text(&m.subject.to_string()),
                quote_text(&m.subject.schema),
                text(m.subject.object.as_deref()),
                text(m.subject.column.as_deref()),
                quote_text(&m.measure),
                quote_text(&m.part),
                m.value
                    .as_deref()
                    .map_or("NULL".to_string(), |v| format!("{}::DOUBLE", quote_text(v))),
                text(m.error.as_deref()),
            )
        })
        .collect();
    for chunk in rows.chunks(500) {
        session.run(&format!(
            "INSERT INTO {LAKE}.{LEDGER}.measurement VALUES {}",
            chunk.join(", ")
        ))?;
    }
    Ok(())
}

/// The measures every table and view has: its rows, and per column the
/// empty values, the distinct values and, where the values add up,
/// their sum, the smallest and the largest. One read of the object. A view of the schemas
/// `quality` and `contract` is measured by how many rows it has.
fn measure_object(
    session: &Session,
    taken: &mut Taken,
    object: &Subject,
) -> Result<Vec<Measurement>, Refusal> {
    let Some(from) = object.from() else {
        return Ok(Vec::new());
    };
    let mut select = vec!["count(*)::DOUBLE".to_string()];
    let mut named = vec![(object.clone(), "row_count")];
    let columns = if tree_and_part(&object.schema).0 == LEDGER {
        Vec::new()
    } else {
        catalog::columns(session, object)?
    };
    for (column, kind) in columns {
        let quoted = quote_name(&column);
        let subject = object.with_column(&column);
        select.push(format!("(count(*) - count({quoted}))::DOUBLE"));
        named.push((subject.clone(), "null_values"));
        select.push(format!("count(DISTINCT {quoted})::DOUBLE"));
        named.push((subject.clone(), "distinct_values"));
        if NUMERIC.iter().any(|n| kind.starts_with(n)) {
            select.push(format!("sum({quoted})::DOUBLE"));
            named.push((subject.clone(), "sum"));
            select.push(format!("min({quoted})::DOUBLE"));
            named.push((subject.clone(), "min"));
            select.push(format!("max({quoted})::DOUBLE"));
            named.push((subject, "max"));
        }
    }
    let read = taken.read(
        session,
        &format!("SELECT {} FROM {from}", select.join(", ")),
    )?;
    Ok(match read {
        Ok(rows) => named
            .into_iter()
            .zip(rows.into_iter().next().unwrap_or_default())
            .map(|((subject, measure), value)| Measurement {
                subject,
                measure: measure.to_string(),
                part: String::new(),
                value,
                error: None,
            })
            .collect(),
        Err(e) => vec![Measurement {
            subject: object.clone(),
            measure: "row_count".to_string(),
            part: String::new(),
            value: None,
            error: Some(e),
        }],
    })
}

/// The measures that follow from what is stated. For a relationship:
/// the rows whose columns are all filled and find no row on the other
/// side (`orphan_rows` on the table, one part per relationship). For a
/// column with `allowed_values`, a `minimum`, a `maximum` or a
/// `pattern`: the rows that break it. Each is taken when a table it
/// reads changed, or when it was stated in this call.
fn measure_stated(
    session: &Session,
    taken: &mut Taken,
    changed: &Changed,
    now: &BTreeMap<Subject, Object>,
) -> Result<Vec<Measurement>, Refusal> {
    let mut measured = Vec::new();
    let restated = changed
        .objects
        .contains(&Subject::object(LEDGER, "relationship"));
    let columns = |json: &str| serde_json::from_str::<Vec<String>>(json).unwrap_or_default();
    for row in session.texts(
        &format!(
            "SELECT id, from_table, to_json(from_columns)::VARCHAR, to_table, \
                    to_json(to_columns)::VARCHAR \
             FROM (SELECT * FROM {LAKE}.{LEDGER}.relationship \
                   QUALIFY row_number() OVER (PARTITION BY from_table, from_columns \
                                              ORDER BY stated_at DESC) = 1) \
             WHERE to_table IS NOT NULL"
        ),
        &[],
    )? {
        let [
            Some(id),
            Some(from),
            Some(from_columns),
            Some(to),
            Some(to_columns),
        ] = row.as_slice()
        else {
            continue;
        };
        let (Some(from), Some(to)) = (Subject::parse(from), Subject::parse(to)) else {
            continue;
        };
        if !(restated || changed.objects.contains(&from) || changed.objects.contains(&to)) {
            continue;
        }
        let (ours, theirs) = (columns(from_columns), columns(to_columns));
        let one = |value: Option<String>, error: Option<String>| Measurement {
            subject: from.clone(),
            measure: "orphan_rows".to_string(),
            part: id.clone(),
            value,
            error,
        };
        let (Some(child), Some(parent)) = (from.from(), to.from()) else {
            continue;
        };
        if !now.contains_key(&from) || !now.contains_key(&to) {
            measured.push(one(
                None,
                Some(format!("{from} or {to} is no table or view of the lake")),
            ));
            continue;
        }
        if ours.is_empty() || ours.len() != theirs.len() {
            measured.push(one(
                None,
                Some("the relationship names no columns, or not as many on each side".to_string()),
            ));
            continue;
        }
        let filled: Vec<String> = ours
            .iter()
            .map(|c| format!("f.{} IS NOT NULL", quote_name(c)))
            .collect();
        let matched: Vec<String> = ours
            .iter()
            .zip(&theirs)
            .map(|(a, b)| format!("p.{} = f.{}", quote_name(b), quote_name(a)))
            .collect();
        let sql = format!(
            "SELECT count(*)::DOUBLE FROM {child} f WHERE {} \
             AND NOT EXISTS (SELECT 1 FROM {parent} p WHERE {})",
            filled.join(" AND "),
            matched.join(" AND ")
        );
        // a column that is not there is the finding; the read is not run
        let there = |object: &Subject, named: &[String]| -> Result<bool, Refusal> {
            let has = catalog::columns(session, object)?;
            Ok(named.iter().all(|c| has.iter().any(|(h, _)| h == c)))
        };
        if !there(&from, &ours)? || !there(&to, &theirs)? {
            measured.push(one(
                None,
                Some(format!(
                    "{from} or {to} has no column of a name the relationship gives"
                )),
            ));
            continue;
        }
        measured.push(match taken.read(session, &sql)? {
            Ok(rows) => one(first(rows), None),
            Err(e) => one(None, Some(e)),
        });
    }
    measure_values(session, taken, changed, now, &mut measured)?;
    Ok(measured)
}

/// What makes a value break a stated rule, as a condition in SQL.
type Breaks = fn(&str, &str, &str) -> String;

/// What can be stated of a column's values and is measured: the
/// property, its measure, and what makes a value break it, given the
/// column as written, the stated value as a JSON literal and the
/// column's type.
const VALUE_RULES: [(&str, &str, Breaks); 4] = [
    (
        "allowed_values",
        "values_not_allowed",
        |column, stated, _| {
            format!(
                "{column}::VARCHAR NOT IN (SELECT unnest(from_json({stated}::JSON, '[\"VARCHAR\"]')))"
            )
        },
    ),
    ("minimum", "values_below_minimum", |column, stated, kind| {
        format!("{column} < CAST(({stated}::JSON->>'$') AS {kind})")
    }),
    ("maximum", "values_above_maximum", |column, stated, kind| {
        format!("{column} > CAST(({stated}::JSON->>'$') AS {kind})")
    }),
    ("pattern", "values_not_matching", |column, stated, _| {
        format!("NOT regexp_matches({column}::VARCHAR, ({stated}::JSON->>'$'))")
    }),
];

/// The rows of each column that break what is stated of its values:
/// outside `allowed_values`, below `minimum`, above `maximum`, or not
/// of the stated `pattern`. Taken when the column's table changed or
/// the fact was stated.
fn measure_values(
    session: &Session,
    taken: &mut Taken,
    changed: &Changed,
    now: &BTreeMap<Subject, Object>,
    measured: &mut Vec<Measurement>,
) -> Result<(), Refusal> {
    let keys: Vec<String> = VALUE_RULES.iter().map(|(k, ..)| quote_text(k)).collect();
    for row in session.texts(
        &format!(
            "SELECT subject, key, value FROM {LAKE}.{LEDGER}.statement \
             WHERE key IN ({}) AND column_name IS NOT NULL \
             QUALIFY row_number() OVER (PARTITION BY subject, key ORDER BY stated_at DESC) = 1",
            keys.join(", ")
        ),
        &[],
    )? {
        let [Some(written), Some(key), Some(stated)] = row.as_slice() else {
            continue;
        };
        let Some(subject) = Subject::parse(written) else {
            continue;
        };
        let (object, Some(column)) = (subject.whole(), subject.column.as_deref()) else {
            continue;
        };
        let Some((_, measure, breaks)) = VALUE_RULES.iter().find(|(k, ..)| k == key) else {
            continue;
        };
        let restated = changed.facts.contains(&(written.clone(), key.clone()));
        if tree_and_part(&object.schema).0 == LEDGER
            || !now.contains_key(&object)
            || !(restated || changed.objects.contains(&object))
        {
            continue;
        }
        let Some(from) = object.from() else {
            continue;
        };
        let kind = catalog::columns(session, &object)?
            .into_iter()
            .find(|(name, _)| name == column)
            .map(|(_, kind)| kind);
        let one = |part: String, value: Option<String>, error: Option<String>| Measurement {
            subject: subject.clone(),
            measure: (*measure).to_string(),
            part,
            value,
            error,
        };
        let Some(kind) = kind else {
            measured.push(one(
                String::new(),
                None,
                Some(format!("{subject} is no column of the lake")),
            ));
            continue;
        };
        // the values that break it, the commonest twenty each as a
        // part, and their rows in all
        let quoted = quote_name(column);
        let sql = format!(
            "WITH o AS (SELECT {quoted}::VARCHAR AS v, count(*)::DOUBLE AS n FROM {from} \
               WHERE {quoted} IS NOT NULL AND {} GROUP BY 1) \
             (SELECT v, n FROM o ORDER BY n DESC, v LIMIT 20) \
             UNION ALL SELECT '', coalesce(sum(n), 0) FROM o",
            breaks(&quoted, &quote_text(stated), &kind)
        );
        match taken.read(session, &sql)? {
            Ok(rows) => {
                let last = rows.len().saturating_sub(1);
                for (i, row) in rows.into_iter().enumerate() {
                    if let [Some(part), value] = row.as_slice() {
                        // a value that is the empty text is told from the total
                        let part = if i < last && part.is_empty() {
                            "''"
                        } else {
                            part
                        };
                        measured.push(one(part.to_string(), value.clone(), None));
                    }
                }
            }
            Err(e) => measured.push(one(String::new(), None, Some(e))),
        }
    }
    Ok(())
}

/// The numbers a view that carries `measure` returns.
fn measure_view(
    session: &Session,
    taken: &mut Taken,
    view: &Subject,
    of: &Subject,
) -> Result<Vec<Measurement>, Refusal> {
    let Some(from) = view.from() else {
        return Ok(Vec::new());
    };
    let part = if catalog::columns(session, view)?
        .iter()
        .any(|(c, _)| c == "part")
    {
        "coalesce(part::VARCHAR, '')"
    } else {
        "''"
    };
    let one = |part: String, value: Option<String>, error: Option<String>| Measurement {
        subject: of.clone(),
        measure: view.to_string(),
        part,
        value,
        error,
    };
    let read = taken.read(
        session,
        &format!("SELECT {part}, value::DOUBLE FROM {from} ORDER BY 1"),
    )?;
    Ok(match read {
        Ok(rows) => rows
            .into_iter()
            .filter_map(|row| match row.as_slice() {
                [Some(part), value] => Some(one(part.clone(), value.clone(), None)),
                _ => None,
            })
            .collect(),
        Err(e) => vec![one(String::new(), None, Some(e))],
    })
}

/// One check, run and stored: the rows it returns break its rule.
fn check(
    session: &Session,
    taken: &mut Taken,
    snapshot: i64,
    view: &Subject,
    rule: Option<&str>,
    severity: Option<&str>,
) -> Result<Check, Refusal> {
    let from = view.from().unwrap_or_default();
    let (broken_rows, error) = match taken.read(session, &format!("SELECT count(*) FROM {from}"))? {
        Ok(rows) => (first(rows).and_then(|n| n.parse::<u64>().ok()), None),
        Err(e) => (None, Some(e)),
    };
    let sample = match broken_rows {
        Some(n) if n > 0 => taken
            .read(
                session,
                &format!("SELECT to_json(list(t))::VARCHAR FROM (SELECT * FROM {from} LIMIT 5) t"),
            )?
            .ok()
            .and_then(first),
        _ => None,
    };
    if taken.storing {
        session.run(&format!(
            "INSERT INTO {LAKE}.{LEDGER}.check_result VALUES ({}, {}, {}, {}, {}, {}, {}, {}, now(), {snapshot})",
            quote_text(&view.to_string()),
            quote_text(&view.schema),
            text(view.object.as_deref()),
            text(rule),
            text(severity),
            broken_rows.map_or("NULL".to_string(), |n| n.to_string()),
            text(sample.as_deref()),
            text(error.as_deref()),
        ))?;
    }
    Ok(Check {
        view: view.to_string(),
        broken_rows,
        error,
        sample,
        severity: severity.map(str::to_string),
        untested: view.schema != format!("{LEDGER}._checks"),
    })
}

/// The kept tables of a call, brought up to date inside its
/// transaction, with the lines each load rejected. `before` is the
/// lineage as the call found it, `graph` the lineage and `objects` the
/// catalog as its statements left them; `made` are the kept tables the
/// call created while it ran.
pub fn bring_up_to_date(
    session: &Session,
    kept: &[Kept],
    graph: &Graph,
    before: &Graph,
    objects: &BTreeMap<Subject, Object>,
    made: &BTreeSet<Subject>,
    changed: &mut Changed,
) -> Result<(Vec<Brought>, Vec<Measurement>), Refusal> {
    let mut done = Vec::new();
    let mut rejected = Vec::new();
    for one in ordered(kept, graph)? {
        let Keeps::Table { table, key, source } = &one.keeps else {
            continue;
        };
        let exists = objects.contains_key(table);
        let own = made.contains(table)
            || before
                .views
                .get(&one.view)
                .is_some_and(|reads| reads.results.contains(table));
        // a table declared before its view is filled by it, while it is
        // empty: what was agreed comes first, the rows follow
        if exists
            && !own
            && count(
                session,
                &format!("SELECT count(*) FROM {}", table.from().unwrap_or_default()),
            )? > 0
        {
            return Err(refused(
                "table_exists",
                format!(
                    "`{TABLE}` on {} names {table}, which is there already and holds rows that \
                     are not this view's. Name a table that is not there yet, or one that was \
                     declared and is still empty.",
                    one.view
                ),
            ));
        }
        // a load reads outside the lake: nothing in the lake says when
        // it is out of date, a caller does
        let due = !exists
            || changed.asked.contains(&one.view)
            || if source.is_some() {
                changed.views.contains(&one.view)
            } else {
                changed.reaches(&one.view, graph.views.get(&one.view))
            };
        if !due {
            continue;
        }
        let mut brought = bring(session, &one.view, table, key, exists)?;
        if made.contains(table) {
            // created earlier in this call: what the call leaves is a
            // new table with these rows
            brought = Brought {
                created: true,
                deleted: 0,
                updated: 0,
                inserted: count(
                    session,
                    &format!("SELECT count(*) FROM {}", table.from().unwrap_or_default()),
                )?,
                ..brought
            };
        }
        if brought.created || brought.deleted + brought.updated + brought.inserted > 0 {
            changed.objects.insert(table.clone());
        }
        if let Some(lines) = brought.rejected {
            rejected.push(Measurement {
                subject: table.clone(),
                measure: "rejected_rows".to_string(),
                part: String::new(),
                value: Some(lines.to_string()),
                error: None,
            });
        }
        done.push(brought);
    }

    session.run("DROP TABLE IF EXISTS temp.main.glossdb_fresh")?;
    Ok((done, rejected))
}

/// The measures and checks that are due after a write, read and, where
/// `taken` stores, written with the snapshot they describe. A read that
/// depends on results stored here is taken only while storing.
fn measure(
    session: &Session,
    taken: &mut Taken,
    snapshot: i64,
    kept: &[Kept],
    graph: &Graph,
    mut changed: Changed,
    rejected: &[Measurement],
) -> Result<Vec<Check>, Refusal> {
    let changed = &mut changed;
    let results = [
        Subject::object(LEDGER, "measurement"),
        Subject::object(LEDGER, "check_result"),
    ];
    // a view that reads no stored result gives the same rows before
    // and while the results are stored
    let apart = |view: &Subject| {
        graph.views.get(view).is_some_and(|reads| {
            !reads.unread && !results.iter().any(|r| reads.objects.contains(r))
        })
    };
    let mut checks = Vec::new();
    // every table the call changed, and every plain view that reads one
    let now = catalog::objects(session)?;
    let kept_views: BTreeSet<&Subject> = kept.iter().map(|k| &k.view).collect();
    let measurements = Subject::object(LEDGER, "measurement");
    let mut measured = rejected.to_vec();
    // a view that reads the measures is measured once this call's are
    // stored: before that it would count the lake as it was
    let mut after_measures = Vec::new();
    for (object, found) in &now {
        // of the ledger, the reads the server made in a call: its tables
        // and the views it is made with are not measured
        if object.schema == LEDGER && !(found.view && graph.views.contains_key(object)) {
            continue;
        }
        if found.view
            && graph
                .views
                .get(object)
                .is_some_and(|reads| reads.objects.contains(&measurements))
        {
            if !kept_views.contains(object) {
                after_measures.push(object);
            }
            continue;
        }
        let due = if found.view {
            !kept_views.contains(object) && changed.reaches(object, graph.views.get(object))
        } else {
            changed.objects.contains(object)
        };
        if due {
            measured.extend(measure_object(session, taken, object)?);
        }
    }
    measured.extend(measure_stated(session, taken, changed, &now)?);
    if !measured.is_empty() {
        store_measurements(session, taken, snapshot, &measured)?;
        changed.objects.insert(measurements.clone());
    }
    let mut own = Vec::new();
    for one in kept {
        if let Keeps::Measure { of } = &one.keeps
            && changed.reaches(&one.view, graph.views.get(&one.view))
            && (taken.storing || apart(&one.view))
        {
            own.extend(measure_view(session, taken, &one.view, of)?);
        }
    }
    if !own.is_empty() {
        store_measurements(session, taken, snapshot, &own)?;
        changed.objects.insert(measurements);
    }
    let mut late = Vec::new();
    for object in after_measures {
        if taken.storing && changed.reaches(object, graph.views.get(object)) {
            late.extend(measure_object(session, taken, object)?);
        }
    }
    if !late.is_empty() {
        store_measurements(session, taken, snapshot, &late)?;
    }
    for one in kept {
        if let Keeps::Check { rule, severity } = &one.keeps
            && changed.reaches(&one.view, graph.views.get(&one.view))
            && (taken.storing || apart(&one.view))
        {
            checks.push(check(
                session,
                taken,
                snapshot,
                &one.view,
                rule.as_deref(),
                severity.as_deref(),
            )?);
        }
    }
    Ok(checks)
}

/// The stage "measure", after the commit of a write and on its
/// connection: the measures and checks the write made due, for the
/// snapshot it committed. Each read is taken by itself first, so one
/// that fails ends nothing; then one transaction stores all results,
/// the failing ones with their error.
pub fn after_write(
    session: &Session,
    snapshot: i64,
    kept: &[Kept],
    graph: &Graph,
    changed: &Changed,
    rejected: &[Measurement],
) -> Result<Vec<Check>, Refusal> {
    let mut taken = Taken::default();
    measure(
        session,
        &mut taken,
        snapshot,
        kept,
        graph,
        changed.clone(),
        rejected,
    )?;
    taken.storing = true;
    loop {
        let known = taken.known.len();
        session.run("BEGIN")?;
        let stored = measure(
            session,
            &mut taken,
            snapshot,
            kept,
            graph,
            changed.clone(),
            rejected,
        )
        .and_then(|checks| {
            session.commit(&Commit {
                author: Actor::server().author(),
                message: format!("the checks and measures of snapshot {snapshot}"),
                results_of: Some(snapshot),
            })?;
            Ok(checks)
        });
        match stored {
            Ok(checks) => return Ok(checks),
            Err(e) => {
                let _ = session.run("ROLLBACK");
                // a read that failed inside is known now: the next run
                // does not take it again
                if e.code() != Some(AGAIN) || taken.known.len() == known {
                    return Err(e);
                }
            }
        }
    }
}

/// On a lake whose newest snapshot is a write without its results (the
/// server was stopped between the two): everything is measured and
/// checked as the lake stands.
pub fn catch_up(session: &Session) -> Result<(), Refusal> {
    let Some(snapshot) = session.unmeasured()? else {
        return Ok(());
    };
    let started = std::time::Instant::now();
    let comments = catalog::comments(session)?;
    let objects = catalog::objects(session)?;
    let kept = crate::kept::kept(&comments, &objects)?;
    let graph = Graph::load(session)?;
    let changed = Changed {
        views: objects
            .iter()
            .filter(|(_, o)| o.view)
            .map(|(s, _)| s.clone())
            .collect(),
        objects: objects.into_keys().collect(),
        ..Changed::default()
    };
    tracing::info!(
        snapshot,
        objects = changed.objects.len(),
        "the newest write has no checks and measures: measuring the lake before it takes calls"
    );
    let checks = after_write(session, snapshot, &kept, &graph, &changed, &[])?;
    tracing::info!(
        snapshot,
        checks = checks.len(),
        seconds = started.elapsed().as_secs(),
        "the lake is measured"
    );
    Ok(())
}

/// The rules on kept queries, on the state the call leaves: a measure
/// returns `value`; a kept table is no view; a view that reads a file is
/// a load, and reads under the location of its declared source.
pub fn validate(
    session: &Session,
    kept: &[Kept],
    graph: &Graph,
    objects: &BTreeMap<Subject, Object>,
) -> Result<(), Refusal> {
    let sources: BTreeMap<String, String> = session
        .texts(
            &format!("SELECT name, location FROM {LAKE}.{LEDGER}.source"),
            &[],
        )?
        .into_iter()
        .filter_map(|row| match row.as_slice() {
            [Some(name), Some(location)] => Some((name.clone(), location.clone())),
            _ => None,
        })
        .collect();
    let mut loads: BTreeMap<&Subject, &str> = BTreeMap::new();
    let mut tables: BTreeMap<&Subject, &Subject> = BTreeMap::new();
    for one in kept {
        if let Some(table) = one.table()
            && let Some(other) = tables.insert(table, &one.view)
        {
            return Err(refused(
                "table_kept_twice",
                format!(
                    "{other} and {} both name {table} under `{TABLE}`. A kept table holds the                      rows of one view.",
                    one.view
                ),
            ));
        }
        match &one.keeps {
            Keeps::Measure { .. } => {
                if !catalog::columns(session, &one.view)?
                    .iter()
                    .any(|(c, _)| c == "value")
                {
                    return Err(refused(
                        "measure_without_value",
                        format!(
                            "{} carries `measure` and returns no column `value`. A measure \
                             returns one number as `value`, or one per part as `part` and \
                             `value`.",
                            one.view
                        ),
                    ));
                }
            }
            Keeps::Table { table, source, .. } => {
                if objects.get(table).is_some_and(|o| o.view) {
                    return Err(refused(
                        "wrong_table_name",
                        format!("`{TABLE}` on {} names {table}, which is a view", one.view),
                    ));
                }
                let Some(source) = source else { continue };
                let Some(location) = sources.get(source) else {
                    return Err(refused(
                        "unknown_source",
                        format!(
                            "`{LOAD}` on {} names the source `{source}`, and gloss.source holds \
                             none of that name. Declare it, in this call or before: INSERT INTO \
                             gloss.source (name, location, description) VALUES ('{source}', \
                             '<directory or URL prefix>', '<what it is>').",
                            one.view
                        ),
                    ));
                };
                loads.insert(&one.view, location);
            }
            Keeps::Check { .. } => {}
        }
    }
    for (view, reads) in &graph.views {
        if reads.files.is_empty() || !objects.contains_key(view) {
            continue;
        }
        let Some(location) = loads.get(view) else {
            return Err(refused(
                "file_outside_load",
                format!(
                    "{view} reads a file ({}). A file is read by a load: give the view's \
                     comment `{LOAD}` with the name of a declared source and `{TABLE}` with \
                     the table for its rows, in the call that creates the view.",
                    reads.files.join(", ")
                ),
            ));
        };
        if let Some(file) = reads.files.iter().find(|f| !under(f, location)) {
            return Err(refused(
                "file_outside_source",
                format!(
                    "{view} reads `{file}`, which is not under the location of its source \
                     (`{location}`). A load reads under its source's location."
                ),
            ));
        }
    }
    Ok(())
}

/// Whether a file a query names lies under a source's location: a path
/// below a directory, part by part, or a URL that starts with a prefix.
fn under(file: &str, location: &str) -> bool {
    use std::path::{Component, Path};
    if location.contains("://") {
        return file.starts_with(location) && !file.contains("/../");
    }
    let file = Path::new(file);
    !location.is_empty()
        && file.starts_with(Path::new(location))
        && !file.components().any(|c| c == Component::ParentDir)
}

#[cfg(test)]
mod tests {
    use super::under;

    #[test]
    fn a_file_is_under_a_location_part_by_part() {
        assert!(under("/d/x/f.csv", "/d/x"));
        assert!(under("/d/x/*.csv", "/d/x/"));
        assert!(!under("/d/xy/f.csv", "/d/x"));
        assert!(!under("/d/x/../y/f.csv", "/d/x"));
        assert!(!under("f.csv", "/d/x"));
        assert!(!under("/d/x/f.csv", ""));
        assert!(under("s3://b/p/f.parquet", "s3://b/p/"));
        assert!(!under("s3://b/q/f.parquet", "s3://b/p/"));
    }
}
