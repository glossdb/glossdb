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

/// Columns by name and type, and those already worked out, by place.
type Columns = Vec<(String, String)>;
type Known = HashMap<(String, String, String), Columns>;

/// The columns of what a query names, from what the caller gave: a table's columns as they are; a view's worked
/// out here from its text and the columns of what it names in turn, so the engine is not asked to bind it. A view
/// whose columns cannot be worked out (it reads a file with a star, or polyglot does not read it) has none.
fn columns_given(place: &Place, given: &Value, known: &mut Known, depth: usize) -> Columns {
    let key = (place.schema.clone(), place.part.clone(), place.name.clone());
    if let Some(columns) = known.get(&key) {
        return columns.clone();
    }
    let text = |row: &Value, key: &str| row[key].as_str().unwrap_or_default().to_string();
    let entry = given.as_array().and_then(|all| {
        all.iter().find(|t| {
            (
                text(t, "schema_name"),
                text(t, "part"),
                text(t, "object_name"),
            ) == key
        })
    });
    let columns = match entry {
        Some(t) if t["columns"].is_array() => t["columns"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| (text(c, "name"), text(c, "type")))
            .collect(),
        // views read views: a hundred deep is a text that names itself
        Some(t) if t["sql"].is_string() && depth < 100 => {
            let query = text(t, "sql");
            let mut made = || -> Result<Vec<(String, String)>, String> {
                let names = names(&query)?;
                let columns: Vec<_> = names
                    .iter()
                    .map(|named| match &named.place {
                        Some(place) => columns_given(place, given, known, depth + 1),
                        None => Vec::new(),
                    })
                    .collect();
                let read = reading(&query, &names, &columns)?;
                let mut made: Vec<(i64, String)> = read["projections"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|p| (p["index"].as_i64().unwrap_or(0), text(p, "name")))
                    .collect();
                made.sort();
                // a star polyglot could not open says nothing about the columns behind it
                if made
                    .iter()
                    .any(|(_, name)| name == "*" || name.ends_with(".*"))
                {
                    return Ok(Vec::new());
                }
                Ok(made
                    .into_iter()
                    .map(|(_, name)| (name, String::new()))
                    .collect())
            };
            made().unwrap_or_default()
        }
        _ => Vec::new(),
    };
    known.insert(key, columns.clone());
    columns
}

/// What a query reads, for a caller that knows what the tables and views it may name are: per output column
/// the columns its value comes from, and the columns that decide its rows, each by its place in the lake.
/// `tables`: `[{schema_name, part, object_name, columns: [{name, type}]}]` for a table, and
/// `[{schema_name, part, object_name, sql}]` for a view, with everything that view reads in the same list. A name
/// the caller gave nothing for is read without columns. An unreadable query answers `{"error": ...}`.
pub fn lineage(query: &str, tables: &Value) -> Value {
    let read = || -> Result<Value, String> {
        let names = names(query)?;
        let mut known = HashMap::new();
        let columns: Vec<Vec<(String, String)>> = names
            .iter()
            .map(|named| match &named.place {
                Some(place) => columns_given(place, tables, &mut known, 0),
                None => Vec::new(),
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
                // polyglot followed the column to a name inside the query and no further: it says so itself
                None if source["sourceKind"] != "table" => {
                    json!({"stops_at": written, "column_name": source["column"]})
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
