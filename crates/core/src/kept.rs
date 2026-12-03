//! Kept queries: the views whose comment says what the server keeps of
//! their result.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::catalog::Object;
use crate::facts::facts;
use crate::ledger::{CHECK, KEY, LOAD, MEASURE, TABLE};
use crate::refusal::{Refusal, refused};
use glossdb_plan::PARTS;

use crate::subject::{Subject, tree_and_part};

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
    Check {
        rule: Option<String>,
        severity: Option<String>,
    },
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

/// Where a kept view lives: a check in the `_checks` of its schema, a
/// view that fills a table in the `_build`, and the table in the same
/// schema. A load lives in the schema of its source.
fn placed(view: &Subject, keeps: &Keeps) -> Result<(), Refusal> {
    let (tree, part) = tree_and_part(&view.schema);
    let name = view.object.as_deref().unwrap_or("");
    let [build, checks] = PARTS;
    match keeps {
        Keeps::Check { .. } if part != Some(checks) => Err(refused(
            "check_outside_checks",
            format!(
                "{view} carries `{CHECK}`. A check lives in the `{checks}` of the schema it \
                 is about: create the view as `{tree}.{checks}.{name}`."
            ),
        )),
        Keeps::Table { .. } if part != Some(build) => Err(refused(
            "step_outside_build",
            format!(
                "{view} carries `{TABLE}`: it is a step, a view whose rows the server keeps in \
                 a table. A step lives in the `{build}` of its schema: create the view as \
                 `{tree}.{build}.{name}`."
            ),
        )),
        Keeps::Table { table, source, .. } => {
            let (of, in_part) = tree_and_part(&table.schema);
            if of != tree || in_part == Some(checks) {
                return Err(refused(
                    "table_outside_schema",
                    format!(
                        "`{TABLE}` on {view} names {table}. A step fills a table of its own \
                         schema: `{tree}.<table>` for one the schema's readers get, \
                         `{tree}.{build}.<table>` for one that only later steps read."
                    ),
                ));
            }
            match source {
                Some(source) if source != tree => Err(refused(
                    "load_outside_source",
                    format!(
                        "{view} loads from the source `{source}` into the schema `{tree}`. A \
                         source's tables live in the schema of its name: create the schemas \
                         `{source}` and `{source}.{build}`, the view as \
                         `{source}.{build}.{name}`, and name its table `{source}.<table>`."
                    ),
                )),
                _ => Ok(()),
            }
        }
        _ => Ok(()),
    }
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
                severity: stated[CHECK]
                    .get("severity")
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
        placed(view, &keeps)?;
        out.push(Kept {
            view: view.clone(),
            keeps,
        });
    }
    Ok(out)
}
