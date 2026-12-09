//! A table put before a person column by column: what the agent
//! declared and stated about it, each column a row the person keeps,
//! drops, renames or remarks on. The table and its facts are read from
//! the lake as they stand; the agent writes nothing but the table's
//! name.

use serde_json::{Map, Value, json};

use glossdb_core::Lake;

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

/// A stated value as a person reads it.
fn plain(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(all) => all.iter().map(plain).collect::<Vec<_>>().join(", "),
        Value::Bool(true) => "yes".to_string(),
        Value::Bool(false) => "no".to_string(),
        other => other.to_string(),
    }
}

/// What a person answered on each table of a source or contract put before them, the newest answer of each: its
/// table and its value, which holds what they were shown.
async fn answers(lake: &Lake, person: &str, schema: &str) -> Result<Vec<(String, Value)>, String> {
    let decided = rows(
        lake,
        person,
        &format!(
            "SELECT q.proposal AS tbl, arg_max(d.value, d.snapshot_id) AS value \
             FROM gloss.rows({0}, 'question') q JOIN gloss.rows({0}, 'decision') d ON d.question_id = q.question_id \
             WHERE q.proposal IS NOT NULL AND d.answer <> 'unknown' AND d.value IS NOT NULL \
             GROUP BY q.proposal",
            quoted(schema)
        ),
    )
    .await?;
    Ok(decided
        .iter()
        .filter_map(|row| {
            let value = serde_json::from_str(row["value"].as_str()?).ok()?;
            Some((row["tbl"].as_str()?.to_string(), value))
        })
        .collect())
}

/// The table as it stands in the lake, or none where no such table is.
pub async fn read(lake: &Lake, person: &str, table: &str) -> Result<Option<Proposal>, String> {
    // a table or a view directly in a schema; the engine names its columns and their types
    let Some((schema, name)) = table.split_once('.') else {
        return Ok(None);
    };
    let there = rows(
        lake,
        person,
        &format!(
            "SELECT 1 AS there FROM gloss.object WHERE live AND part = '' AND schema_name = {} AND object_name = {}",
            quoted(schema),
            quoted(name)
        ),
    )
    .await?;
    if there.is_empty() {
        return Ok(None);
    }
    let named = |part: &str| format!("\"{}\"", part.replace('"', "\"\""));
    let declared = rows(
        lake,
        person,
        &format!(
            "SELECT column_name, column_type AS data_type FROM (DESCRIBE {}.{})",
            named(schema),
            named(name)
        ),
    )
    .await?;
    if declared.is_empty() {
        return Ok(None);
    }
    let stated = rows(
        lake,
        person,
        &format!(
            "SELECT concat_ws('.', schema_name, object_name, nullif(column_name, '')) AS subject, \
               property AS key, value::VARCHAR AS value FROM gloss.fact({}) \
             WHERE part = '' AND object_name = {} ORDER BY 1, 2",
            quoted(schema),
            quoted(name)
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
    let answers = answers(lake, person, schema).await?;
    // a column is seen where a person was shown one of this name, type and facts, in this table or another of
    // the same source or contract, and left it as it was
    let seen_in = |name: &str, data_type: &str, facts: &Map<String, Value>| -> Option<String> {
        let as_shown = json!({ "column": name, "type": data_type, "facts": facts });
        let mut found: Vec<&str> = answers
            .iter()
            .filter(|(_, value)| !touched(value).contains(&name))
            .filter(|(_, value)| {
                value["shown"]
                    .as_array()
                    .is_some_and(|shown| shown.contains(&as_shown))
            })
            .map(|(tbl, _)| tbl.as_str())
            .collect();
        found.sort_by_key(|tbl| (*tbl != table, *tbl));
        found.first().map(|tbl| (*tbl).to_string())
    };
    Ok(Some(Proposal {
        last: answers
            .iter()
            .find(|(tbl, _)| tbl == table)
            .map(|(_, value)| value.clone()),
        table: table.to_string(),
        facts: facts_of(table),
        columns: declared
            .iter()
            .filter_map(|row| {
                let name = row["column_name"].as_str()?.to_string();
                let data_type = row["data_type"].as_str()?.to_string();
                let mut facts = facts_of(&format!("{table}.{name}"));
                facts.remove("reason");
                Some(Column {
                    seen_in: seen_in(&name, &data_type, &facts),
                    facts,
                    data_type,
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
            .filter_map(|key| Some(json!({ "title": key, "value": plain(self.facts.get(*key)?) })))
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
                        (key, value) => format!("{}: {}", key.replace('_', " "), plain(value)),
                    })
                    .collect();
                json!({
                    "name": c.name,
                    "type": c.data_type,
                    "meaning": c.facts.get("description").map(plain),
                    "tags": tags,
                    "path": format!("{}.{}", self.table, c.name),
                    "seen_in": c.seen_in.as_ref().map(|tbl| {
                        if *tbl == self.table {
                            "before".to_string()
                        } else {
                            format!("{tbl}.{}", c.name)
                        }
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

    /// The columns as they are put before the person: each with its
    /// type and what is stated about it. Kept with the answer, so that
    /// the answer says what it was given on.
    pub fn shown(&self) -> Value {
        self.columns
            .iter()
            .map(|c| json!({ "column": c.name, "type": c.data_type, "facts": c.facts }))
            .collect()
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
        lines.push(json!({ "title": "Left out", "value": plain(drop) }));
    }
    if let Some(rename) = value.get("rename").and_then(Value::as_object) {
        let all: Vec<String> = rename
            .iter()
            .map(|(old, new)| format!("{old} → {}", plain(new)))
            .collect();
        lines.push(json!({ "title": "Renamed", "value": all.join(", ") }));
    }
    if let Some(notes) = value.get("notes").and_then(Value::as_object) {
        for (column, note) in notes {
            lines.push(json!({ "title": column, "value": plain(note) }));
        }
    }
    if let Some(missing) = value.get("missing") {
        lines.push(json!({ "title": "Missing", "value": plain(missing) }));
    }
    Value::Array(lines)
}
