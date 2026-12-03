//! Outcomes as JSON, the one shape both interfaces answer in.

use glossdb_core::{Called, Cell, Check, Moved, Outcome, Rows};
use serde_json::{Map, Value, json};

/// A cell as JSON. A map whose keys are texts is an object; another map
/// is a list of its keys and values.
fn cell_json(cell: &Cell) -> Value {
    match cell {
        Cell::Null => Value::Null,
        Cell::Bool(is) => json!(is),
        Cell::Int(number) => json!(number),
        Cell::Float(number) => json!(number),
        Cell::Text(text) => json!(text),
        Cell::List(cells) => cells.iter().map(cell_json).collect(),
        Cell::Fields(fields) => Value::Object(
            fields
                .iter()
                .map(|(name, cell)| (name.clone(), cell_json(cell)))
                .collect(),
        ),
        Cell::Pairs(pairs) => {
            let named: Option<Map<String, Value>> = pairs
                .iter()
                .map(|(key, value)| match key {
                    Cell::Text(key) => Some((key.clone(), cell_json(value))),
                    _ => None,
                })
                .collect();
            named.map_or_else(
                || {
                    pairs
                        .iter()
                        .map(|(key, value)| json!({ "key": cell_json(key), "value": cell_json(value) }))
                        .collect()
                },
                Value::Object,
            )
        }
    }
}

/// A read's rows as JSON objects, one per row.
pub fn rows_json(rows: &Rows) -> Value {
    rows.rows
        .iter()
        .map(|row| {
            Value::Object(
                rows.columns
                    .iter()
                    .zip(row)
                    .map(|((name, _), cell)| (name.clone(), cell_json(cell)))
                    .collect(),
            )
        })
        .collect()
}

fn read_json(rows: &Rows) -> Value {
    let columns: Value = rows
        .columns
        .iter()
        .map(|(name, kind)| json!({ "name": name, "type": kind }))
        .collect();
    json!({
        "columns": columns,
        "rows": rows_json(rows),
        "row_count": rows.rows.len(),
        "truncated": rows.truncated,
    })
}

/// One outcome per statement: a read is `{columns, rows, row_count,
/// truncated}`, anything else `{done}`.
pub fn outcomes_json(outcomes: &[Outcome]) -> Result<Value, String> {
    outcomes
        .iter()
        .map(|outcome| match outcome {
            Outcome::Done(done) => Ok(json!({ "done": done })),
            Outcome::Rows(rows) => Ok(read_json(rows)),
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Value::Array)
}

/// The checks that are not green, each with its severity; one that
/// nobody tested says so.
fn open_checks(checks: &[Check]) -> Vec<Value> {
    checks
        .iter()
        .filter(|c| c.broken_rows != Some(0))
        .map(|c| {
            let mut open = match (&c.error, c.broken_rows) {
                (Some(error), _) => json!({ "check": c.view, "error": error }),
                (None, rows) => json!({
                    "check": c.view, "broken_rows": rows,
                    "rows": c.sample.as_deref().and_then(|s| serde_json::from_str::<Value>(s).ok()),
                }),
            };
            open["severity"] = json!(c.severity);
            if c.untested {
                open["untested"] = json!(true);
            }
            open
        })
        .collect()
}

/// How many moved measures a call's answer lists. A reload of many
/// tables moves thousands; all of them are in `gloss.drift`.
const MOVED_LISTED: usize = 40;

/// How far a measure moved, as a share of the larger of its two values;
/// one that appeared or went away moved all the way.
fn distance(moved: &Moved) -> f64 {
    match (moved.before, moved.now) {
        (Some(before), Some(now)) => {
            let larger = before.abs().max(now.abs());
            if larger == 0.0 {
                0.0
            } else {
                (now - before).abs() / larger
            }
        }
        _ => 1.0,
    }
}

/// What a call left behind: the snapshot, the facts stated, the kept
/// tables brought up to date, what the snapshot changed table by table,
/// the checks that are not green, the measures that moved.
pub fn closing(called: &Called) -> Value {
    if !called.wrote {
        return json!({ "status": "read" });
    }
    let (touched, same): (Vec<_>, Vec<_>) = called
        .brought
        .iter()
        .partition(|b| b.created || b.deleted + b.updated + b.inserted > 0);
    let mut moved: Vec<&Moved> = called.moved.iter().collect();
    moved.sort_by(|a, b| distance(b).total_cmp(&distance(a)));
    let mut answer = json!({
        "status": "committed",
        "snapshot": called.snapshot,
        "facts_stated": called.stated,
        "comments_carried_over": called.carried_over,
        "kept_tables": touched
            .iter()
            .map(|b| {
                let mut kept = json!({
                    "table": b.table, "of": b.view, "created": b.created, "written_whole": b.whole,
                    "deleted": b.deleted, "updated": b.updated, "inserted": b.inserted,
                });
                if let Some(lines) = b.rejected {
                    kept["rejected_rows"] = json!(lines);
                    kept["rejected"] = json!(b.rejected_sample.as_deref()
                        .and_then(|s| serde_json::from_str::<Value>(s).ok()));
                }
                if !b.retyped.is_empty() {
                    kept["retyped"] = b.retyped.iter().map(|(column, was, now, differ)| json!({
                        "column": column, "was": was, "now": now, "values_that_differ": differ,
                    })).collect();
                }
                kept
            })
            .collect::<Vec<_>>(),
        "kept_tables_unchanged": same.len(),
        "changed": called
            .changed
            .iter()
            .map(|c| json!({
                "table": c.table, "rows_inserted": c.inserted, "rows_deleted": c.deleted,
                "rows_updated": c.updated,
                // a retyped column is written anew, so the feed counts every
                // value: its count is that of the values that differ
                "values_changed": c.values.iter()
                    .filter_map(|(column, n)| {
                        let retyped = called.brought.iter()
                            .filter(|b| b.table == c.table)
                            .flat_map(|b| &b.retyped)
                            .find(|(name, ..)| name == column);
                        match retyped {
                            Some((_, _, _, differ)) => differ.map(|d| (column.clone(), json!(d))),
                            None => Some((column.clone(), json!(n))),
                        }
                    })
                    .filter(|(_, n)| n != &json!(0))
                    .collect::<serde_json::Map<String, Value>>(),
            }))
            .collect::<Vec<_>>(),
        "checks_run": called.checks.len(),
        "not_measured": called.unmeasured,
        "checks_not_green": open_checks(&called.checks),
        "checks_in_lake": json!({
            "not_green": called.checks_not_green,
            "green_and_untested": called.checks_green_untested,
        }),
        "moved_count": moved.len(),
        "moved": moved
            .iter()
            .take(MOVED_LISTED)
            .map(|m| json!({ "subject": m.subject, "measure": m.measure, "part": m.part, "before": m.before, "value": m.now }))
            .collect::<Vec<_>>(),
    });
    if let (true, Some(snapshot)) = (moved.len() > MOVED_LISTED, called.snapshot) {
        answer["moved_all"] = json!(format!(
            "SELECT * FROM gloss.drift WHERE snapshot_id = {snapshot}"
        ));
    }
    answer
}

#[cfg(test)]
mod tests {
    use glossdb_core::{Actor, ActorKind, Config, Lake};

    /// A read that returns a time with its zone, a date, a decimal and a
    /// list is written as JSON: the types a lake's own tables hold.
    #[tokio::test]
    async fn the_types_a_lake_holds_are_written_as_json() {
        let dir = tempfile::tempdir().unwrap();
        let lake = Lake::open(Config::directory(dir.path())).await.unwrap();
        let actor = Actor {
            kind: ActorKind::Person,
            id: "p1".into(),
        };
        let called = lake
            .call(
                actor,
                None,
                "SELECT now() AS z, current_date AS d, 1.50::DECIMAL(9,2) AS n, ['a', 'b'] AS l, \
                 stated_at FROM gloss.property",
                None,
            )
            .await
            .unwrap();
        let json = super::outcomes_json(&called.outcomes).unwrap();
        let row = &json[0]["rows"][0];
        assert!(row["z"].is_string() && row["stated_at"].is_string());
        assert_eq!(row["l"], serde_json::json!(["a", "b"]));
    }

    /// A check that is not green is named with its severity, and one
    /// written in the lake as tested by nobody.
    #[tokio::test]
    async fn a_check_that_is_not_green_is_named_with_its_severity_and_as_untested() {
        let dir = tempfile::tempdir().unwrap();
        let lake = Lake::open(Config::directory(dir.path())).await.unwrap();
        let actor = Actor {
            kind: ActorKind::Agent,
            id: "a1".into(),
        };
        let called = lake
            .call(
                actor,
                None,
                r#"CREATE SCHEMA s; CREATE SCHEMA s._checks; CREATE TABLE s.t AS SELECT 1 AS a;
                   CREATE VIEW s._checks.c AS SELECT * FROM s.t;
                   COMMENT ON VIEW s._checks.c IS '{"check": {"rule": "k1", "severity": "minor"}, "reason": "w1"}'"#,
                Some("r1"),
            )
            .await
            .unwrap();
        let open = &super::closing(&called)["checks_not_green"];
        let mine = open
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["check"] == "s._checks.c")
            .expect("the check is named");
        assert_eq!(mine["severity"], "minor");
        assert_eq!(mine["untested"], true);
        // the answer also says how the lake's checks stand as a whole:
        // one not green, and none that is green and tested by nobody
        let closing = super::closing(&called);
        assert_eq!(closing["checks_in_lake"]["not_green"], 1);
        assert_eq!(closing["checks_in_lake"]["green_and_untested"], 0);
        let again = lake
            .call(
                Actor {
                    kind: ActorKind::Agent,
                    id: "a1".into(),
                },
                None,
                r#"CREATE VIEW s._checks.d AS SELECT * FROM s.t WHERE a > 1;
                   COMMENT ON VIEW s._checks.d IS '{"check": {"rule": "k2", "severity": "major"}, "reason": "w1"}'"#,
                Some("r2"),
            )
            .await
            .unwrap();
        // a later call did not run the first check, and still counts it
        let closing = super::closing(&again);
        assert_eq!(closing["checks_in_lake"]["not_green"], 1);
        assert_eq!(closing["checks_in_lake"]["green_and_untested"], 1);
    }
}
