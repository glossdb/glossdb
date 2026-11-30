//! What a query names before it is bound, from the tree DuckDB parses
//! (`json_serialize_sql`). The bound plan of a query that reads a file
//! cannot be had, so this is where a file read is seen.

use crate::Unread;
use serde_json::Value;

/// Something a query reads rows from, as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Relation {
    /// A table or a view by name; a part is empty where the query left
    /// it out. A file named in place of a table is one of these too: it
    /// is told from a table by the catalog not holding it.
    Named {
        catalog: String,
        schema: String,
        name: String,
    },
    /// A table function, with the texts among the arguments it takes by
    /// position: for a reader of files, the paths.
    Function { name: String, texts: Vec<String> },
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Every text constant under `v`.
fn texts(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Array(items) => items.iter().for_each(|i| texts(i, out)),
        Value::Object(fields) => {
            if text(v, "class") == "CONSTANT" {
                let literal = &v["literal"];
                if text(literal, "kind") == "STRING" {
                    out.push(text(literal, "text").to_string());
                }
            } else {
                fields.values().for_each(|f| texts(f, out));
            }
        }
        _ => {}
    }
}

fn collect(v: &Value, out: &mut Vec<Relation>) {
    match v {
        Value::Array(items) => items.iter().for_each(|i| collect(i, out)),
        Value::Object(fields) => {
            match text(v, "type") {
                "BASE_TABLE" => out.push(Relation::Named {
                    catalog: text(v, "catalog_name").to_string(),
                    schema: text(v, "schema_name").to_string(),
                    name: text(v, "table_name").to_string(),
                }),
                "TABLE_FUNCTION" => {
                    let function = &v["function"];
                    let mut found = Vec::new();
                    // an argument given by name is parsed as a comparison
                    // (`delim = ','`) or carries its name
                    for argument in function["arguments"]
                        .as_array()
                        .map_or(&[][..], Vec::as_slice)
                    {
                        let given = &argument["expression"];
                        if text(argument, "name").is_empty() && text(given, "class") != "COMPARISON"
                        {
                            texts(given, &mut found);
                        }
                    }
                    out.push(Relation::Function {
                        name: text(function, "function_name").to_string(),
                        texts: found,
                    });
                }
                _ => {}
            }
            // a function's arguments may hold a query of their own
            fields.values().for_each(|f| collect(f, out));
        }
        _ => {}
    }
}

fn called(v: &Value, out: &mut Vec<(String, String)>) {
    match v {
        Value::Array(items) => items.iter().for_each(|i| called(i, out)),
        Value::Object(fields) => {
            if text(v, "class") == "FUNCTION" {
                let call = (
                    text(v, "schema").to_string(),
                    text(v, "function_name").to_string(),
                );
                if !out.contains(&call) {
                    out.push(call);
                }
            }
            fields.values().for_each(|f| called(f, out));
        }
        _ => {}
    }
}

/// Every function a parsed query calls, table functions included, each
/// with the schema it is written with or an empty one.
pub fn functions_in(tree: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    called(tree, &mut out);
    out
}

/// The names the common table expressions under `v` define.
fn defined(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Array(items) => items.iter().for_each(|i| defined(i, out)),
        Value::Object(fields) => {
            if let Some(map) = v.get("cte_map").and_then(|m| m.get("map")) {
                for entry in map.as_array().map_or(&[][..], Vec::as_slice) {
                    out.push(text(entry, "key").to_string());
                }
            }
            fields.values().for_each(|f| defined(f, out));
        }
        _ => {}
    }
}

/// Everything a parsed query reads rows from, in the order written,
/// subqueries and common table expressions included. A name the query
/// defines itself, as a common table expression, is left out.
pub fn relations_in(tree: &Value) -> Vec<Relation> {
    let mut out = Vec::new();
    collect(tree, &mut out);
    let mut own = Vec::new();
    defined(tree, &mut own);
    out.retain(|r| {
        !matches!(r, Relation::Named { catalog, schema, name }
            if catalog.is_empty() && schema.is_empty() && own.contains(name))
    });
    out
}

/// Everything the queries of one `json_serialize_sql` result read rows
/// from: see [`relations_in`].
pub fn relations(json: &str) -> Result<Vec<Relation>, Unread> {
    let value: Value = serde_json::from_str(json).map_err(|e| Unread::Format(e.to_string()))?;
    if value.get("error").and_then(Value::as_bool) != Some(false) {
        return Err(crate::refused_by_engine(
            &value,
            "neither statements nor an error",
        ));
    }
    Ok(relations_in(&value["statements"]))
}
