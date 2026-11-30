//! Kept queries: the views whose comment says what the server keeps of
//! their result.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::catalog::Object;
use crate::facts::facts;
use crate::ledger::{CHECK, KEY, LOAD, MEASURE, TABLE};
use crate::refusal::{Refusal, refused};
use crate::subject::Subject;

/// What the server keeps of a view's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Keeps {
    /// The rows, as a table of the lake. `key` tells its rows apart;
    /// `source` is the declared source a load reads under.
    Table {
        table: Subject,
        key: Vec<String>,
        source: Option<String>,
    },
    /// The count of rows, and a few of them: each breaks the rule.
    Check { rule: Option<String> },
    /// The numbers it returns, about `of`.
    Measure { of: Subject },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub view: Subject,
    pub keeps: Keeps,
}

impl Kept {
    /// The table the server keeps for this view.
    pub fn table(&self) -> Option<&Subject> {
        match &self.keeps {
            Keeps::Table { table, .. } => Some(table),
            _ => None,
        }
    }
}

fn table_of(view: &Subject, stated: &serde_json::Map<String, Value>) -> Result<Keeps, Refusal> {
    let named = stated.get(TABLE).and_then(Value::as_str).unwrap_or("");
    let table = Subject::parse(named)
        .filter(|t| t.object.is_some() && t.column.is_none() && t != view)
        .ok_or_else(|| {
            refused(
                "wrong_table_name",
                format!(
                    "`{TABLE}` on {view} names `{named}`. It names the table the server keeps \
                     the view's rows in, as `<schema>.<table>`, and not the view itself."
                ),
            )
        })?;
    let key = match stated.get(KEY) {
        Some(Value::Array(columns)) => columns
            .iter()
            .filter_map(|c| c.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    };
    Ok(Keeps::Table {
        table,
        key,
        source: stated.get(LOAD).and_then(Value::as_str).map(str::to_string),
    })
}

/// The kept queries the comments of the lake's views state.
pub fn kept(
    comments: &BTreeMap<Subject, String>,
    objects: &BTreeMap<Subject, Object>,
) -> Result<Vec<Kept>, Refusal> {
    let mut out = Vec::new();
    for (view, comment) in comments {
        if !objects.get(view).is_some_and(|o| o.view) {
            continue;
        }
        let Some(stated) = facts(comment) else {
            continue;
        };
        let ways: Vec<&str> = [TABLE, CHECK, MEASURE]
            .into_iter()
            .filter(|k| stated.contains_key(*k))
            .collect();
        let keeps = match ways.as_slice() {
            [] if stated.contains_key(LOAD) => {
                return Err(refused(
                    "load_without_table",
                    format!(
                        "{view} carries `{LOAD}` and no `{TABLE}`. A view over a file has no \
                         history and changes without a write, so the server keeps its rows: \
                         name the table for them under `{TABLE}`, as `<schema>.<table>`."
                    ),
                ));
            }
            [] => continue,
            [way] if *way == TABLE => table_of(view, &stated)?,
            [way] if *way == CHECK => Keeps::Check {
                rule: stated[CHECK]
                    .get("rule")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            },
            [_] => Keeps::Measure {
                of: stated[MEASURE]
                    .get("of")
                    .and_then(Value::as_str)
                    .and_then(Subject::parse)
                    .unwrap_or_else(|| view.clone()),
            },
            several => {
                return Err(refused(
                    "kept_two_ways",
                    format!(
                        "{view} carries {}. A view is kept one way: as a table, as a check or \
                         as a measure.",
                        several
                            .iter()
                            .map(|k| format!("`{k}`"))
                            .collect::<Vec<_>>()
                            .join(" and ")
                    ),
                ));
            }
        };
        out.push(Kept {
            view: view.clone(),
            keeps,
        });
    }
    Ok(out)
}
