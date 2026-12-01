//! A table put before a person column by column: what the agent
//! declared and stated about it, each column a row the person keeps,
//! drops, renames or remarks on. The table and its facts are read from
//! the lake as they stand; the agent writes nothing but the table's
//! name.

use serde_json::{Map, Value, json};

use glossdb_core::{Actor, Lake};

use crate::CallLog;
use crate::card::{quoted, rows};

/// One column as declared and stated.
struct Column {
    name: String,
    data_type: String,
    facts: Map<String, Value>,
    /// The table a person already saw this column in, as it stands now,
    /// and left as it was.
    seen_in: Option<String>,
}

pub struct Proposal {
    table: String,
    facts: Map<String, Value>,
    columns: Vec<Column>,
    /// What the person answered when they last saw this table.
    last: Option<Value>,
}

/// The columns a person changed, left out or remarked on in an answer.
fn touched(value: &Value) -> Vec<&str> {
    let keys = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|map| map.keys().map(String::as_str))
    };
    value
        .get("drop")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .chain(keys("rename"))
        .chain(keys("notes"))
        .collect()
}

/// The columns of `table` that a person has seen before as they stand
/// now: in a table put before them earlier, this one or another, a
/// column of the same name stated the same facts when they answered,
/// and they left it as it was. Each with the table it was seen in, this
/// table first.
async fn seen(
    lake: &Lake,
    log: &CallLog,
    person: &Actor,
    table: &str,
) -> Result<(Vec<(String, String)>, Option<Value>), String> {
    let decided = rows(
        lake,
        log,
        person,
        "SELECT q.proposal AS tbl, arg_max(d.value, d.stated_at) AS value \
         FROM gloss.question q JOIN gloss.decision d ON d.question_id = q.id \
         WHERE q.proposal IS NOT NULL AND d.answer <> 'unknown' AND d.value IS NOT NULL \
         GROUP BY q.proposal",
    )
    .await?;
    let answer_on = |tbl: &str| -> Option<Value> {
        let row = decided
            .iter()
            .find(|row| row["tbl"].as_str() == Some(tbl))?;
        serde_json::from_str(row["value"].as_str()?).ok()
    };
    let same = rows(
        lake,
        log,
        person,
        &format!(
            "WITH decided AS ( \
               SELECT q.proposal AS tbl, max(d.stated_at) AS at \
               FROM gloss.question q JOIN gloss.decision d ON d.question_id = q.id \
               WHERE q.proposal IS NOT NULL AND d.answer <> 'unknown' AND d.value IS NOT NULL \
               GROUP BY q.proposal), \
             then_rows AS ( \
               SELECT d.tbl, s.subject, s.key, s.value \
               FROM decided d JOIN gloss.statement s \
                 ON starts_with(s.subject, d.tbl || '.') AND s.stated_at <= d.at \
               QUALIFY row_number() OVER (PARTITION BY d.tbl, s.subject, s.key \
                                          ORDER BY s.stated_at DESC) = 1), \
             then_ AS ( \
               SELECT tbl, split_part(subject, '.', 3) AS column_name, \
                      string_agg(key || '=' || value, chr(10) ORDER BY key) AS facts \
               FROM then_rows WHERE value IS NOT NULL GROUP BY ALL), \
             now_rows AS ( \
               SELECT subject, key, value FROM gloss.statement \
               WHERE starts_with(subject, {0} || '.') \
               QUALIFY row_number() OVER (PARTITION BY subject, key ORDER BY stated_at DESC) = 1), \
             now_ AS ( \
               SELECT split_part(subject, '.', 3) AS column_name, \
                      string_agg(key || '=' || value, chr(10) ORDER BY key) AS facts \
               FROM now_rows WHERE value IS NOT NULL GROUP BY ALL) \
             SELECT n.column_name, t.tbl FROM now_ n JOIN then_ t USING (column_name, facts) \
             ORDER BY (t.tbl = {0}) DESC, t.tbl",
            quoted(table)
        ),
    )
    .await?;
    let mut found: Vec<(String, String)> = Vec::new();
    for row in &same {
        let (Some(column), Some(tbl)) = (row["column_name"].as_str(), row["tbl"].as_str()) else {
            continue;
        };
        let left_as_it_was = answer_on(tbl).is_some_and(|value| !touched(&value).contains(&column));
        if left_as_it_was && !found.iter().any(|(c, _)| c == column) {
            found.push((column.to_string(), tbl.to_string()));
        }
    }
    Ok((found, answer_on(table)))
}

/// A stated value as a person reads it.
fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(all) => all.iter().map(shown).collect::<Vec<_>>().join(", "),
        Value::Bool(true) => "yes".to_string(),
        Value::Bool(false) => "no".to_string(),
        other => other.to_string(),
    }
}

/// The table as it stands in the lake, or none where no such table is.
pub async fn read(
    lake: &Lake,
    log: &CallLog,
    person: &Actor,
    table: &str,
) -> Result<Option<Proposal>, String> {
    let declared = rows(
        lake,
        log,
        person,
        &format!(
            "SELECT column_name, data_type FROM duckdb_columns() \
             WHERE database_name = current_database() \
               AND schema_name || '.' || table_name = {} ORDER BY column_index",
            quoted(table)
        ),
    )
    .await?;
    if declared.is_empty() {
        return Ok(None);
    }
    let stated = rows(
        lake,
        log,
        person,
        &format!(
            "SELECT subject, key, value FROM (SELECT * FROM gloss.statement \
               QUALIFY row_number() OVER (PARTITION BY subject, key ORDER BY stated_at DESC) = 1) \
             WHERE value IS NOT NULL AND (subject = {0} OR starts_with(subject, {0} || '.'))",
            quoted(table)
        ),
    )
    .await?;
    let facts_of = |subject: &str| -> Map<String, Value> {
        stated
            .iter()
            .filter(|row| row["subject"].as_str() == Some(subject))
            .filter_map(|row| {
                let value = serde_json::from_str(row["value"].as_str()?).ok()?;
                Some((row["key"].as_str()?.to_string(), value))
            })
            .collect()
    };
    let (seen, last) = seen(lake, log, person, table).await?;
    Ok(Some(Proposal {
        last,
        table: table.to_string(),
        facts: facts_of(table),
        columns: declared
            .iter()
            .filter_map(|row| {
                let name = row["column_name"].as_str()?.to_string();
                Some(Column {
                    seen_in: seen
                        .iter()
                        .find(|(column, _)| *column == name)
                        .map(|(_, tbl)| tbl.clone()),
                    facts: facts_of(&format!("{table}.{name}")),
                    data_type: row["data_type"].as_str()?.to_string(),
                    name,
                })
            })
            .collect(),
    }))
}

impl Proposal {
    /// The table as the card's template takes it.
    pub fn view(&self) -> Value {
        let about_table: Vec<Value> = ["grain", "key"]
            .iter()
            .filter_map(|key| Some(json!({ "title": key, "value": shown(self.facts.get(*key)?) })))
            .collect();
        let columns: Vec<Value> = self
            .columns
            .iter()
            .map(|c| {
                // what is stated beside the meaning, each as a short tag
                let tags: Vec<String> = c
                    .facts
                    .iter()
                    .filter(|(key, _)| {
                        !matches!(key.as_str(), "description" | "reason" | "quality")
                    })
                    .map(|(key, value)| match (key.as_str(), value) {
                        ("required", Value::Bool(true)) => "required".to_string(),
                        ("required", _) => "may be empty".to_string(),
                        (key, value) => format!("{}: {}", key.replace('_', " "), shown(value)),
                    })
                    .collect();
                json!({
                    "name": c.name,
                    "type": c.data_type,
                    "meaning": c.facts.get("description").map(shown),
                    "tags": tags,
                    "seen_in": c.seen_in.as_ref().map(|tbl| {
                        if *tbl == self.table { "before" } else { tbl.as_str() }
                    }),
                })
            })
            .collect();
        let (seen, open): (Vec<Value>, Vec<Value>) =
            columns.into_iter().partition(|c| !c["seen_in"].is_null());
        json!({
            "table": self.table,
            "about": about_table,
            "columns": open,
            "seen": seen,
            "last": self.last.as_ref().map(given),
        })
    }

    /// What the card sent: the columns dropped, renamed and remarked on,
    /// and what is missing. An empty object where the person changed
    /// nothing.
    pub fn answered(&self, sent: &Map<String, Value>) -> Value {
        let text = |key: String| {
            sent.get(&key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
        };
        let (mut drop, mut rename, mut notes) = (Vec::new(), Map::new(), Map::new());
        for c in &self.columns {
            if text(format!("c.{}.keep", c.name)).is_none() {
                drop.push(json!(c.name));
            }
            if let Some(name) = text(format!("c.{}.name", c.name)).filter(|n| *n != c.name) {
                rename.insert(c.name.clone(), json!(name));
            }
            if let Some(note) = text(format!("c.{}.note", c.name)) {
                notes.insert(c.name.clone(), json!(note));
            }
        }
        let mut value = Map::new();
        if !drop.is_empty() {
            value.insert("drop".into(), json!(drop));
        }
        if !rename.is_empty() {
            value.insert("rename".into(), Value::Object(rename));
        }
        if !notes.is_empty() {
            value.insert("notes".into(), Value::Object(notes));
        }
        if let Some(missing) = text("missing".to_string()) {
            value.insert("missing".into(), json!(missing));
        }
        Value::Object(value)
    }
}

/// A stored answer as a person reads it.
pub fn given(value: &Value) -> Value {
    let mut lines = Vec::new();
    if let Some(drop) = value.get("drop") {
        lines.push(json!({ "title": "Left out", "value": shown(drop) }));
    }
    if let Some(rename) = value.get("rename").and_then(Value::as_object) {
        let all: Vec<String> = rename
            .iter()
            .map(|(old, new)| format!("{old} → {}", shown(new)))
            .collect();
        lines.push(json!({ "title": "Renamed", "value": all.join(", ") }));
    }
    if let Some(notes) = value.get("notes").and_then(Value::as_object) {
        for (column, note) in notes {
            lines.push(json!({ "title": column, "value": shown(note) }));
        }
    }
    if let Some(missing) = value.get("missing") {
        lines.push(json!({ "title": "Missing", "value": shown(missing) }));
    }
    Value::Array(lines)
}
