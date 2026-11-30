//! Outcomes as JSON, the one shape both interfaces answer in.

use arrow::datatypes::SchemaRef;
use arrow::record_batch::RecordBatch;
use glossdb_core::{Called, Check, Outcome};
use serde_json::{Value, json};

/// A read's rows as JSON objects, one per row.
pub fn rows_json(batches: &[RecordBatch]) -> Result<Value, String> {
    if batches.iter().all(|b| b.num_rows() == 0) {
        return Ok(json!([]));
    }
    let mut writer = arrow_json::ArrayWriter::new(Vec::new());
    let refs: Vec<&RecordBatch> = batches.iter().collect();
    writer.write_batches(&refs).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    serde_json::from_slice(&writer.into_inner()).map_err(|e| e.to_string())
}

fn read_json(
    schema: &SchemaRef,
    batches: &[RecordBatch],
    truncated: bool,
) -> Result<Value, String> {
    let columns: Value = schema
        .fields()
        .iter()
        .map(|f| json!({ "name": f.name(), "type": f.data_type().to_string() }))
        .collect();
    Ok(json!({
        "columns": columns,
        "rows": rows_json(batches)?,
        "row_count": batches.iter().map(RecordBatch::num_rows).sum::<usize>(),
        "truncated": truncated,
    }))
}

/// One outcome per statement: a read is `{columns, rows, row_count,
/// truncated}`, anything else `{done}`.
pub fn outcomes_json(outcomes: &[Outcome]) -> Result<Value, String> {
    outcomes
        .iter()
        .map(|outcome| match outcome {
            Outcome::Done(done) => Ok(json!({ "done": done })),
            Outcome::Rows {
                schema,
                batches,
                truncated,
            } => read_json(schema, batches, *truncated),
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Value::Array)
}

/// The checks that are not green.
fn open_checks(checks: &[Check]) -> Vec<Value> {
    checks
        .iter()
        .filter(|c| c.broken_rows != Some(0))
        .map(|c| match (&c.error, c.broken_rows) {
            (Some(error), _) => json!({ "check": c.view, "error": error }),
            (None, rows) => json!({ "check": c.view, "broken_rows": rows }),
        })
        .collect()
}

/// What a call left behind: the snapshot, the facts stated, the kept
/// tables brought up to date, what the snapshot changed table by table,
/// the checks that are not green, the measures that moved.
pub fn closing(called: &Called) -> Value {
    if !called.wrote {
        return json!({ "status": "read" });
    }
    json!({
        "status": "committed",
        "snapshot": called.snapshot,
        "facts_stated": called.stated,
        "comments_carried_over": called.carried_over,
        "kept_tables": called
            .brought
            .iter()
            .map(|b| json!({
                "table": b.table, "of": b.view, "created": b.created, "written_whole": b.whole,
                "deleted": b.deleted, "updated": b.updated, "inserted": b.inserted,
            }))
            .collect::<Vec<_>>(),
        "changed": called
            .changed
            .iter()
            .map(|c| json!({
                "table": c.table, "rows_inserted": c.inserted, "rows_deleted": c.deleted,
                "rows_updated": c.updated,
                "values_changed": c.values.iter().map(|(column, n)| (column.clone(), json!(n))).collect::<serde_json::Map<String, Value>>(),
            }))
            .collect::<Vec<_>>(),
        "checks_run": called.checks.len(),
        "checks_not_green": open_checks(&called.checks),
        "moved": called
            .moved
            .iter()
            .map(|m| json!({ "subject": m.subject, "measure": m.measure, "part": m.part, "before": m.before, "now": m.now }))
            .collect::<Vec<_>>(),
    })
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
}
