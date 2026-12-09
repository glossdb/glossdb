//! The door: what the server reads from a caller's statement with polyglot-sql, in Rust, right after the engine
//! ran it. The engine judges whether a statement is right; this reads what a schema or a view statement made,
//! and what a view's query reads column by column. `functions/lineage.rs` offers the same reading inside the engine.

use polyglot_sql::expressions::{AlterViewAction, TableRef};
use std::sync::OnceLock;

use polyglot_sql::query_analysis::{AnalyzeQueryOptions, analyze_query};
use polyglot_sql::validation::ValidationSchema;
use polyglot_sql::{DialectType, Expression, generate, parse_one};
use serde_json::{Value, json};

/// A table or view by its place in the lake: the source or contract, the part (`''`, `_build`, `_checks`), its name.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub schema: String,
    pub part: String,
    pub name: String,
}

impl Place {
    /// A name of up to three parts as the lake reads it: `<schema>.<name>`, `<schema>.<part>.<name>`, or either
    /// after the catalog `lake`. None for a name without a schema: it is in no source or contract.
    fn of(catalog: Option<&str>, schema: Option<&str>, name: &str) -> Option<Place> {
        // polyglot gives the parts before the last two as one: `lake.<schema>` for `lake.<schema>.<part>.<name>`
        let catalog = catalog.map(|c| match c.get(..5) {
            Some(lake) if lake.eq_ignore_ascii_case("lake.") => &c[5..],
            _ => c,
        });
        let (schema, part) = match (catalog, schema?) {
            (Some(catalog), part) if !catalog.eq_ignore_ascii_case("lake") => (catalog, part),
            (_, schema) => (schema, ""),
        };
        Some(Place {
            schema: schema.to_string(),
            part: part.to_string(),
            name: name.to_string(),
        })
    }

    fn named(name: &TableRef) -> Option<Place> {
        Place::of(
            name.catalog.as_ref().map(|c| c.name.as_str()),
            name.schema.as_ref().map(|s| s.name.as_str()),
            &name.name.name,
        )
    }
}

/// What a statement made, as far as the server acts on it.
#[derive(Debug)]
pub enum Made {
    /// `CREATE SCHEMA <name>`: a source or a contract.
    Schema(String),
    /// `CREATE VIEW`: the view, and its query as polyglot writes it.
    View { view: Place, query: String },
    /// `ALTER VIEW … RENAME TO`: the view under its new name.
    Renamed { from: Place, to: Place },
}

/// What the statement made. None for every other statement, for a temporary view and for a view outside a source
/// or contract. `Err`: polyglot does not read the statement, with its words.
pub fn made(statement: &str) -> Result<Option<Made>, String> {
    // the parsed statement is as deep as the statement is nested: it is used and dropped where it was made
    with_stack(|| of(parse_one(statement, DialectType::DuckDB).map_err(|e| e.to_string())?))?
}

/// polyglot-sql calls itself once for each nested part of a statement, with about 10 KiB of stack each time, and
/// not every pass of it grows its stack (tobilg/polyglot#602). On the thread of a call a view over 200 branches of
/// `UNION ALL` ended the process: a stack that runs out cannot be caught. So polyglot runs on a pool of its own
/// whose threads have a large stack; there its own guard on depth answers before the stack ends.
/// FIXME: experimental. To take out when polyglot reads deep statements on an ordinary stack. The library is not
/// ours: where it panics, the statement is one it cannot read.
fn with_stack<T: Send>(work: impl FnOnce() -> T + Send) -> Result<T, String> {
    let guarded = || std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
    match pool() {
        Some(pool) => pool.install(guarded),
        None => guarded(),
    }
    .map_err(|_| "polyglot-sql stopped on this statement".to_string())
}

fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .stack_size(256 << 20)
            .thread_name(|i| format!("glossdb-sql-{i}"))
            .build()
            .ok()
    })
    .as_ref()
}

/// One answer per item, the items side by side on the pool's threads: polyglot reads one statement on one thread,
/// so many statements are read in parallel here.
pub fn each<I: Sync, O: Send>(items: &[I], answer: impl Fn(&I) -> O + Sync) -> Vec<O> {
    use rayon::prelude::*;
    match pool() {
        Some(pool) => pool.install(|| items.par_iter().map(&answer).collect()),
        None => items.iter().map(&answer).collect(),
    }
}

/// What a query reads, for a caller that knows the columns of the tables and views it may name: per output column
/// the columns its value comes from, and the columns that decide its rows, each by its place in the lake.
/// `tables`: `[{schema_name, part, object_name, columns: [{name, type}]}]`. A name the caller gave no columns for
/// is read without them. An unreadable query answers `{"error": ...}`.
pub fn lineage(query: &str, tables: &Value) -> Value {
    let read = || -> Result<Value, String> {
        let names = names(query)?;
        let text = |row: &Value, key: &str| row[key].as_str().unwrap_or_default().to_string();
        let columns: Vec<Vec<(String, String)>> = names
            .iter()
            .map(|named| {
                let known = named.place.as_ref().and_then(|place| {
                    tables.as_array()?.iter().find(|t| {
                        (
                            text(t, "schema_name"),
                            text(t, "part"),
                            text(t, "object_name"),
                        ) == (place.schema.clone(), place.part.clone(), place.name.clone())
                    })
                });
                known
                    .and_then(|t| t["columns"].as_array())
                    .into_iter()
                    .flatten()
                    .map(|c| (text(c, "name"), text(c, "type")))
                    .collect()
            })
            .collect();
        let read = reading(query, &names, &columns)?;
        // a source as polyglot names it, by its place: the name as written is the join
        let placed = |source: &Value| {
            let written = source["table"].as_str().unwrap_or_default();
            let place = names
                .iter()
                .find(|named| named.written == written)
                .and_then(|named| named.place.as_ref());
            match place {
                Some(place) => {
                    json!({"schema_name": place.schema, "part": place.part, "object_name": place.name,
                                      "column_name": source["column"]})
                }
                None => json!({"written": written, "column_name": source["column"]}),
            }
        };
        let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
        let columns: Vec<Value> = list(&read["projections"])
            .iter()
            .map(|p| {
                json!({"name": p["name"], "position": p["index"], "made_by": p["transformKind"],
                       "from": list(&p["upstream"]).iter().map(placed).collect::<Vec<_>>()})
            })
            .collect();
        let rows: Vec<Value> = list(&read["columnUses"])
            .iter()
            .flat_map(|used| {
                list(&used["references"])
                    .iter()
                    .map(|source| {
                        let mut by = placed(source);
                        by["used_in"] = used["context"].clone();
                        by
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        Ok(json!({"columns": columns, "rows": rows}))
    };
    read().unwrap_or_else(|why| json!({"error": why}))
}

fn of(parsed: Expression) -> Result<Option<Made>, String> {
    Ok(match parsed {
        Expression::CreateSchema(made) => match made.name.as_slice() {
            [name] => Some(Made::Schema(name.name.clone())),
            [catalog, name] if catalog.name.eq_ignore_ascii_case("lake") => {
                Some(Made::Schema(name.name.clone()))
            }
            _ => None,
        },
        Expression::CreateView(made) if !made.temporary => match Place::named(&made.name) {
            Some(view) => Some(Made::View {
                view,
                query: generate(&made.query, DialectType::DuckDB).map_err(|e| e.to_string())?,
            }),
            None => None,
        },
        Expression::AlterView(altered) => {
            let Some(from) = Place::named(&altered.name) else {
                return Ok(None);
            };
            altered.actions.iter().find_map(|action| match action {
                AlterViewAction::Rename(to) => Some(Made::Renamed {
                    from: from.clone(),
                    to: Place {
                        name: to.name.name.clone(),
                        ..from.clone()
                    },
                }),
                _ => None,
            })
        }
        _ => None,
    })
}

/// A table or view a query names, as written and by its place.
pub struct Named {
    pub written: String,
    pub place: Option<Place>,
    /// The schema polyglot is told for it: the parts before its name, without the catalog `lake`.
    schema: Option<String>,
    table: String,
    parts: Vec<String>,
}

impl Named {
    /// The name as SQL, each part quoted as the caller's parts were read.
    pub fn sql(&self) -> String {
        let quoted = |part: &String| format!("\"{}\"", part.replace('"', "\"\""));
        self.parts.iter().map(quoted).collect::<Vec<_>>().join(".")
    }
}

fn analysis(query: &str, schema: Option<ValidationSchema>) -> Result<Value, String> {
    let options = AnalyzeQueryOptions {
        complexity_guard: None,
        dialect: DialectType::DuckDB,
        schema,
    };
    with_stack(|| {
        let read = analyze_query(&without_brackets(query)?, options).map_err(|e| e.to_string())?;
        serde_json::to_value(read).map_err(|e| e.to_string())
    })?
}

/// The query with a join in brackets written without them: `FROM (a JOIN b ON …)` is `FROM a JOIN b ON …`.
/// DuckLake stores every join of a view in brackets, and polyglot gives no columns for a star over one
/// (tobilg/polyglot#597). Only a FROM that is nothing but such a join, without a name of its own, is changed.
/// The same for a value list named from outside, which DuckLake stores as `(SELECT * FROM (VALUES …) AS x) AS v(a, b)`
/// and polyglot reads as one column.
/// FIXME: both go when polyglot reads the forms DuckLake stores.
fn without_brackets(query: &str) -> Result<String, String> {
    // a join in brackets, also inside further brackets: `((a JOIN b) JOIN c)`
    fn join(mut source: &Expression) -> Option<&polyglot_sql::expressions::JoinedTable> {
        while let Expression::Paren(inside) = source {
            source = &inside.this;
        }
        match source {
            Expression::JoinedTable(join)
                if join.alias.is_none() && join.lateral_views.is_empty() =>
            {
                Some(join)
            }
            _ => None,
        }
    }
    let lone = |select: &polyglot_sql::expressions::Select| match select
        .from
        .as_ref()
        .map(|f| f.expressions.as_slice())
    {
        Some([only]) => join(only).cloned(),
        _ => None,
    };
    let parsed = parse_one(query, DialectType::DuckDB).map_err(|e| e.to_string())?;
    let lifted = polyglot_sql::traversal::transform_map(parsed, &|expression| {
        Ok(match expression {
            Expression::Select(mut select) => {
                while let Some(mut join) = lone(&select) {
                    select.from.as_mut().expect("a FROM with one source").expressions = vec![join.left];
                    join.joins.append(&mut select.joins);
                    select.joins = join.joins;
                }
                Expression::Select(select)
            }
            // `(SELECT * FROM (…) AS x) AS v(a, b)`: the names go to the source inside, `(…) AS x(a, b)`
            Expression::Subquery(mut outer) if !outer.column_aliases.is_empty() => {
                if let Expression::Select(select) = &mut outer.this
                    && matches!(select.expressions.as_slice(), [Expression::Star(star)]
                        if star.table.is_none() && star.except.is_none() && star.replace.is_none() && star.rename.is_none())
                    && select.joins.is_empty()
                    && select.where_clause.is_none()
                    && select.group_by.is_none()
                    && select.qualify.is_none()
                    && select.limit.is_none()
                    && !select.distinct
                    && let Some([Expression::Subquery(inner)]) =
                        select.from.as_mut().map(|from| from.expressions.as_mut_slice())
                    && inner.column_aliases.is_empty()
                {
                    inner.column_aliases = std::mem::take(&mut outer.column_aliases);
                }
                Expression::Subquery(outer)
            }
            other => other,
        })
    })
    .map_err(|e| e.to_string())?;
    generate(&lifted, DialectType::DuckDB).map_err(|e| e.to_string())
}

/// The tables and views a query names, before anything is known about their columns.
pub fn names(query: &str) -> Result<Vec<Named>, String> {
    let read = analysis(query, None)?;
    let text = |row: &Value, key: &str| row[key].as_str().map(str::to_string);
    Ok(read["baseTables"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let (catalog, schema, table) = (
                text(row, "catalog"),
                text(row, "schema"),
                text(row, "table")?,
            );
            let lake = catalog
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case("lake"));
            Some(Named {
                written: text(row, "name")?,
                place: Place::of(catalog.as_deref(), schema.as_deref(), &table),
                parts: [catalog.clone(), schema.clone(), Some(table.clone())]
                    .into_iter()
                    .flatten()
                    .collect(),
                schema: match (catalog.filter(|_| !lake), schema) {
                    (Some(catalog), Some(schema)) => Some(format!("{catalog}.{schema}")),
                    (_, schema) => schema,
                },
                table,
            })
        })
        .collect())
}

/// What a query reads, as `analyze_query` gives it: per output column the columns its value comes from, and the
/// columns its joins, filters and groups use. `columns` holds, for each name of `names`, the columns the engine
/// gave for it (name and type), or none where the engine knows no such table.
pub fn reading(
    query: &str,
    names: &[Named],
    columns: &[Vec<(String, String)>],
) -> Result<Value, String> {
    let tables: Vec<Value> = names
        .iter()
        .zip(columns)
        .filter(|(_, columns)| !columns.is_empty())
        .map(|(named, columns)| {
            let columns: Vec<Value> = columns
                .iter()
                .map(|(name, kind)| json!({"name": name, "type": kind}))
                .collect();
            json!({"name": named.table, "schema": named.schema, "columns": columns})
        })
        .collect();
    let schema = serde_json::from_value(json!({ "tables": tables })).map_err(|e| e.to_string())?;
    analysis(query, Some(schema))
}

/// The tables and views a query names, each as written with its place in the lake: what a later read joins on.
pub fn reads(names: &[Named]) -> Value {
    names
        .iter()
        .map(|named| match &named.place {
            Some(place) => json!({"written": named.written, "schema_name": place.schema, "part": place.part, "object_name": place.name}),
            None => json!({"written": named.written}),
        })
        .collect()
}
