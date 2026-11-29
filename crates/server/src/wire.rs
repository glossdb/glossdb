//! Outcomes as JSON, the one shape both interfaces answer in.

use arrow::datatypes::SchemaRef;
use arrow::record_batch::RecordBatch;
use glossdb_lake::{Called, Check, Outcome};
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

/// What a call left behind: the snapshot, the facts stated, the checks
/// that are not green.
pub fn closing(called: &Called) -> Value {
    match called.snapshot {
        None => json!({ "status": "read" }),
        Some(snapshot) => json!({
            "status": "committed",
            "snapshot": snapshot,
            "facts_stated": called.stated,
            "checks_run": called.checks.len(),
            "checks_not_green": open_checks(&called.checks),
        }),
    }
}
