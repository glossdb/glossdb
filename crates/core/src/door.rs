//! The door: what the server reads from a caller's statement with polyglot-sql, in Rust, right after the engine
//! ran it. The engine judges whether a statement is right; this reads what a schema or a view statement made,
//! and what a view's query reads column by column. `functions/lineage.rs` offers the same reading inside the engine.

use polyglot_sql::expressions::TableRef;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use polyglot_sql::query_analysis::{AnalyzeQueryOptions, analyze_query};
use polyglot_sql::validation::ValidationSchema;
use polyglot_sql::{DialectType, Expression, generate, parse_one};
use serde_json::{Value, json};

/// A table or view by its place in the lake: the source or contract, the part (`''`, `_build`, `_checks`, `_rows`), its name.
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

/// What a query reads, for a caller that knows what the tables and views it may name are: per output column
/// the columns its value comes from, and the columns that decide its rows, each by its place in the lake.
/// `tables`: `[{schema_name, part, object_name, columns: [{name, type}]}]`, a table's columns as DuckLake records
/// them, a view's as the engine binds it. A name the caller gave nothing for is read without columns. An unreadable
/// query answers `{"error": ...}`.
pub fn lineage(query: &str, tables: &Value) -> Value {
    let read = || -> Result<Value, String> {
        let mut names = names(query)?;
        let text = |row: &Value, key: &str| row[key].as_str().unwrap_or_default().to_string();
        // the engine finds a name in any case: a place is spelled as the lake spells it
        let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        let entry_of = |place: &Place| {
            tables.as_array().into_iter().flatten().find(|t| {
                same(&text(t, "schema_name"), &place.schema)
                    && same(&text(t, "part"), &place.part)
                    && same(&text(t, "object_name"), &place.name)
            })
        };
        for named in &mut names {
            if let Some(place) = named.place.as_mut()
                && let Some(t) = entry_of(place)
            {
                place.schema = text(t, "schema_name");
                place.part = text(t, "part");
                place.name = text(t, "object_name");
            }
        }
        let names = names;
        let given = |place: &Place| {
            let entry = entry_of(place);
            let columns = entry.and_then(|t| t["columns"].as_array());
            columns
                .into_iter()
                .flatten()
                .map(|c| (text(c, "name"), text(c, "type")))
                .collect()
        };
        let columns: Vec<Vec<(String, String)>> = names
            .iter()
            .map(|named| named.place.as_ref().map(given).unwrap_or_default())
            .collect();
        let read = reading(query, &names, &columns)?;
        let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
        // a source as polyglot names it, by its place
        let placed = |source: &Value| -> Vec<Value> {
            let column = source["column"].as_str().unwrap_or_default();
            let table = source["table"].as_str();
            let at_place = |at: usize, column: &str| {
                // a column the table has, as the table spells it
                let column = columns[at]
                    .iter()
                    .find(|(name, _)| same(name, column))
                    .map_or(column, |(name, _)| name.as_str());
                names[at].place.as_ref().map(|place| {
                    json!({"schema_name": place.schema, "part": place.part, "object_name": place.name,
                           "column_name": column})
                })
            };
            let has = |at: usize, column: &str| {
                columns[at]
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(column))
            };
            let row = |at: usize| -> Vec<Value> {
                columns[at]
                    .iter()
                    .filter_map(|(name, _)| at_place(at, name))
                    .collect()
            };
            // a table or view of the lake, by the name as written
            let named = table.and_then(|written| names.iter().position(|n| n.written == written));
            if let Some(at) = named.filter(|at| names[*at].place.is_some()) {
                // the table's own name in place of a column, its alias or without one its bare name, is the
                // table's row (`hash(t)`): every column of it. Any other name stands as it is written
                let own = match source["sourceAlias"].as_str() {
                    Some(alias) => alias,
                    None => names[at].table.as_str(),
                };
                return match own.eq_ignore_ascii_case(column) && !has(at, column) {
                    true => row(at),
                    false => at_place(at, column).into_iter().collect(),
                };
            }
            // a name of the query's own. Inside a branch of a set operation polyglot names a column's source as
            // the branch does: where that is a table's bare name, the tables of the query with that name that
            // have the column (in several branches, each of them)
            let found: Vec<Value> = (0..names.len())
                .filter(|at| {
                    table.is_some_and(|bare| names[*at].table.eq_ignore_ascii_case(bare))
                        && has(*at, column)
                })
                .filter_map(|at| at_place(at, column))
                .collect();
            match table {
                _ if !found.is_empty() => found,
                // the name the engine prints for a list of values written into the query: constants
                Some(written) if written.eq_ignore_ascii_case("valueslist") => {
                    vec![json!({"constants": true})]
                }
                Some(written) if source["sourceKind"] == "table" => {
                    vec![json!({"written": written, "column_name": column})]
                }
                // followed to a name inside the query and not to a table, or to no name at all: not read further
                _ => vec![json!({"inside": table.unwrap_or_default(), "column_name": column})],
            }
        };
        let columns: Vec<Value> = list(&read["projections"])
            .iter()
            .map(|p| {
                json!({"name": p["name"], "position": p["index"], "made_by": p["transformKind"],
                       "from": list(&p["upstream"]).iter().flat_map(placed).collect::<Vec<_>>()})
            })
            .collect();
        let rows: Vec<Value> = list(&read["columnUses"])
            .iter()
            .flat_map(|used| {
                list(&used["references"])
                    .iter()
                    .flat_map(placed)
                    .map(|mut by| {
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

/// polyglot's reading of a query, given the columns of what it names (`tables`, as polyglot's schema) or nothing.
/// The same text with the same columns reads the same, so an answer is kept for the process and worked out once:
/// a view that many views read is not read again for each of them.
fn analysis(query: &str, tables: Option<Value>) -> Result<Arc<Value>, String> {
    type Kept = HashMap<(String, String), Result<Arc<Value>, String>>;
    static KEPT: OnceLock<Mutex<Kept>> = OnceLock::new();
    let kept = KEPT.get_or_init(Default::default);
    let key = (
        query.to_string(),
        tables.as_ref().map(Value::to_string).unwrap_or_default(),
    );
    if let Some(read) = kept.lock().ok().and_then(|kept| kept.get(&key).cloned()) {
        return read;
    }
    let read = || -> Result<Arc<Value>, String> {
        let schema: Option<ValidationSchema> = match tables {
            Some(tables) => Some(serde_json::from_value(tables).map_err(|e| e.to_string())?),
            None => None,
        };
        let options = AnalyzeQueryOptions {
            complexity_guard: None,
            dialect: DialectType::DuckDB,
            schema,
        };
        with_stack(|| {
            let read = analyze_query(query, options).map_err(|e| e.to_string())?;
            serde_json::to_value(read)
                .map(Arc::new)
                .map_err(|e| e.to_string())
        })?
    }();
    if let Ok(mut kept) = kept.lock() {
        // texts of a lake's views, a few thousand at most; past that the oldest are not worth telling apart
        if kept.len() >= 8192 {
            kept.clear();
        }
        kept.insert(key, read.clone());
    }
    read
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
            // the catalog `lake` is where every name is: polyglot gives it alone for a name of three parts and
            // as `lake.<schema>` for one of four
            let catalog = catalog.and_then(|c| match c.get(..5) {
                Some(lake) if lake.eq_ignore_ascii_case("lake.") => Some(c[5..].to_string()),
                _ if c.eq_ignore_ascii_case("lake") => None,
                _ => Some(c),
            });
            Some(Named {
                written: text(row, "name")?,
                place: Place::of(catalog.as_deref(), schema.as_deref(), &table),
                parts: [catalog.clone(), schema.clone(), Some(table.clone())]
                    .into_iter()
                    .flatten()
                    .collect(),
                schema: match (catalog, schema) {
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
) -> Result<Arc<Value>, String> {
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
    analysis(query, Some(json!({ "tables": tables })))
}
