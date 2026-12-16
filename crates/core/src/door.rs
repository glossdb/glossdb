//! The door: what the server reads from a caller's statement with polyglot-sql, in Rust, right after the engine
//! ran it. The engine judges whether a statement is right; this reads what a schema or a view statement made,
//! and what a view's query reads column by column. `functions/lineage.rs` offers the same reading inside the engine.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use polyglot_sql::expressions::{Column, Null, Raw, TableRef};
use polyglot_sql::query_analysis::{AnalyzeQueryOptions, analyze_query};
use polyglot_sql::traversal::{ExpressionWalk, get_tables, transform_all};
use polyglot_sql::validation::ValidationSchema;
use polyglot_sql::{DialectType, Expression, generate, parse_one};
use serde::Deserialize;
use serde_json::{Value, json};

/// A table or view by its place in the lake: the source or contract, the part (`''`, `_build`, `_checks`, `_rows`), its name.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub schema: String,
    pub part: String,
    pub name: String,
}

impl Place {
    /// Whether it is the same place: the engine finds a name in any case.
    fn is(&self, other: &Place) -> bool {
        same(&self.schema, &other.schema)
            && same(&self.part, &other.part)
            && same(&self.name, &other.name)
    }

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
    /// A statement polyglot takes as text without reading it, `CREATE MACRO` among them: the engine has what it made.
    Text,
}

/// What the statement made. None for every other statement, for a temporary view and for a view outside a source
/// or contract. `Err`: polyglot does not read the statement, with its words.
pub fn made(statement: &str) -> Result<Option<Made>, String> {
    // the parsed statement is as deep as the statement is nested: it is used and dropped where it was made
    with_stack(|| of(parse_one(statement, DialectType::DuckDB).map_err(|e| e.to_string())?))?
}

/// polyglot-sql calls itself once for each nested part of a statement, with about 10 KiB of stack each time, and
/// not every pass of it grows its stack. On a thread of 2 MiB a query of 200 nested subqueries ends the process
/// (run on 0.14.9): a stack that runs out cannot be caught. So polyglot runs on a pool of its own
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

/// What a query reads, for a caller that knows what the things it names are: for each output column the columns its
/// value comes from, and the columns that decide its rows, each by its place in the lake.
/// `named`: `[{schema_name, part, object_name, columns: [{name, type}]}]`, a table's columns as DuckLake records
/// them, a view's as the engine binds it; and for a macro in place of the columns its `kind` and `forms`,
/// `[{parameters, query}]`. A name the caller gave nothing for is read without columns. The answer:
/// `{columns: [the output columns], edges: [{column_name, basis, made_by, needs, in_column}]}`, or `{error}`.
pub fn lineage(query: &str, named: &Value) -> Value {
    let read = || -> Result<Value, String> {
        let query = &with_macros(query, named)?;
        let names = names(query)?;
        let by_string = calls(query)?.iter().any(|c| match c.as_slice() {
            [name] => same(name, "query_table") || same(name, "query"),
            _ => false,
        });
        let text = |row: &Value, key: &str| row[key].as_str().unwrap_or_default().to_string();
        let at = |t: &Value| Place {
            schema: text(t, "schema_name"),
            part: text(t, "part"),
            name: text(t, "object_name"),
        };
        let given = |place: &Place| {
            let entry = named
                .as_array()
                .into_iter()
                .flatten()
                .find(|t| t["kind"].is_null() && place.is(&at(t)));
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
        // one source as polyglot names it: the edges it is, of the output column `name` or with none of its rows
        let edges = |source: &Value, name: &str, basis: &str, made_by: &Value| -> Vec<Value> {
            let column = source["column"].as_str().unwrap_or_default();
            let table = source["table"].as_str();
            let edge = |basis: &str, made_by: Value, needs: Value, in_column: Option<&str>| json!({"column_name": name, "basis": basis, "made_by": made_by, "needs": needs, "in_column": in_column});
            // a table or view of the lake, by the name as written
            let at = table.and_then(|written| names.iter().position(|n| n.written == written));
            if let Some((at, place)) = at.and_then(|at| Some((at, names[at].place.as_ref()?))) {
                let needs = json!({"schema_name": place.schema, "part": place.part, "object_name": place.name});
                // a column the table has, as the table spells it
                let has = columns[at].iter().find(|(c, _)| same(c, column));
                // the table's own name in place of a column, its alias or without one its bare name, is the
                // table's row (`hash(t)`): every column of it. Any other name stands as it is written
                let own = source["sourceAlias"].as_str().unwrap_or(&names[at].table);
                let all = has.is_none() && same(own, column);
                let read: Vec<&str> = match all {
                    true => columns[at].iter().map(|(c, _)| c.as_str()).collect(),
                    false => vec![has.map_or(column, |(c, _)| c.as_str())],
                };
                return read
                    .into_iter()
                    .map(|c| edge(basis, made_by.clone(), needs.clone(), Some(c)))
                    .collect();
            }
            match table {
                // the name the engine prints for a list of values written into the query: constants
                Some(written) if same(written, "valueslist") => {
                    vec![edge(basis, made_by.clone(), Value::Null, None)]
                }
                // a file, or a function of the engine
                Some(_) if source["sourceKind"] == "table" && !by_string => Vec::new(),
                // followed to a name inside the query and not to a table, or to no name at all: not read further
                inside => {
                    let on = inside.filter(|name| !name.is_empty()).unwrap_or(column);
                    let what = match basis {
                        "rows" => format!("{} on {on}", made_by.as_str().unwrap_or_default()),
                        _ => format!("value from {on}"),
                    };
                    vec![edge("not read", what.into(), Value::Null, None)]
                }
            }
        };
        let mut found = Vec::new();
        for p in &list(&read["projections"]) {
            let name = p["name"].as_str().unwrap_or_default();
            for source in &list(&p["upstream"]) {
                found.extend(edges(source, name, "value", &p["transformKind"]));
            }
        }
        for used in &list(&read["columnUses"]) {
            for source in &list(&used["references"]) {
                found.extend(edges(source, "", "rows", &used["context"]));
            }
        }
        let columns: Vec<Value> = list(&read["projections"])
            .iter()
            .map(|p| p["name"].clone())
            .collect();
        Ok(json!({"columns": columns, "edges": found, "by_string": by_string}))
    };
    read().unwrap_or_else(|why| json!({"error": why}))
}

/// The engine finds a name in any case.
fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

#[derive(Deserialize)]
struct Macro {
    schema_name: String,
    part: String,
    object_name: String,
    kind: String,
    forms: Vec<Form>,
}
/// A macro's text for one number of parameters, as a query.
#[derive(Deserialize)]
struct Form {
    parameters: Vec<String>,
    query: String,
}

/// The query with the text of each macro in place of its call: polyglot does not follow a call to what it reads.
/// The text stands there with its parameters as NULL, and the call's arguments beside it, where they count as what
/// they are: part of a scalar macro's value, and what decides the rows of a table macro.
fn with_macros(query: &str, named: &Value) -> Result<String, String> {
    let macros: Vec<Macro> = named
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| !t["kind"].is_null())
        .map(|t| Macro::deserialize(t).map_err(|e| e.to_string()))
        .collect::<Result<_, _>>()?;
    match macros.is_empty() {
        true => Ok(query.to_string()),
        false => with_stack(|| in_place(query, &[], &macros, &[]).map_err(|e| e.to_string()))?,
    }
}

/// `parameters`: those of the macro whose text `query` is. `within`: the macros whose texts it stands in. One that
/// calls itself is not followed again; the engine refuses such a call.
fn in_place(
    query: &str,
    parameters: &[String],
    macros: &[Macro],
    within: &[&Macro],
) -> polyglot_sql::Result<String> {
    let body = |call: &[String],
                kind: &str,
                args: &[Expression]|
     -> polyglot_sql::Result<Option<Expression>> {
        let called = macros.iter().find(|m| match call {
            [schema, part @ .., name] => {
                m.kind == kind
                    && same(&m.schema_name, schema)
                    && same(&m.part, part.first().map_or("", String::as_str))
                    && same(&m.object_name, name)
            }
            _ => false,
        });
        // the form that takes so many arguments, defaults among its parameters
        let form = called.and_then(|m| {
            m.forms
                .iter()
                .filter(|f| f.parameters.len() >= args.len())
                .min_by_key(|f| f.parameters.len())
        });
        let (Some(called), Some(form)) = (called, form) else {
            return Ok(None);
        };
        if within.iter().any(|m| std::ptr::eq(*m, called)) {
            return Ok(None);
        }
        let text = in_place(
            &form.query,
            &form.parameters,
            macros,
            &[within, &[called]].concat(),
        )?;
        let args = args.iter().map(|arg| match arg {
            Expression::NamedArgument(named) => generate(&named.value, DialectType::DuckDB),
            arg => generate(arg, DialectType::DuckDB),
        });
        let args = args.collect::<Result<Vec<_>, _>>()?;
        let sql = match (called.kind.as_str(), args.is_empty()) {
            ("scalar macro", _) => format!(
                "coalesce({})",
                [vec![format!("({text})")], args].concat().join(", ")
            ),
            (_, true) => format!("({text})"),
            (_, false) => format!(
                "(SELECT * FROM ({text}) WHERE ({}) IS NOT NULL)",
                args.join(", ")
            ),
        };
        Ok(Some(Expression::Raw(Raw { sql })))
    };
    let query = parse_one(query, DialectType::DuckDB)?;
    // a parameter, or a field of one: before a point, the name of a table in the text comes first
    let tables: Vec<String> = get_tables(&query)
        .into_iter()
        .filter_map(|t| match t {
            Expression::Table(t) => Some(t.alias.as_ref().unwrap_or(&t.name).name.clone()),
            _ => None,
        })
        .collect();
    let is_parameter = |c: &Column| match &c.table {
        Some(of) => {
            parameters.iter().any(|p| same(p, &of.name))
                && !tables.iter().any(|t| same(t, &of.name))
        }
        None => parameters.iter().any(|p| same(p, &c.name.name)),
    };
    let read = transform_all(query, &|node| match node {
        Expression::Column(c) if is_parameter(&c) => Ok(Expression::Null(Null)),
        node => {
            let (kind, args) = match &node {
                Expression::MethodCall(call) => ("scalar macro", &call.args),
                Expression::Function(call) => ("table macro", &call.args),
                _ => return Ok(node),
            };
            let text = called(&node)
                .map(|name| body(&name, kind, args))
                .transpose()?;
            Ok(text.flatten().unwrap_or(node))
        }
    })?;
    generate(&read, DialectType::DuckDB)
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
        Expression::CreateView(made) if !made.temporary => Some(Made::View {
            // the engine makes a view named without a schema in `main`
            view: Place::named(&made.name).unwrap_or(Place {
                schema: "main".into(),
                part: String::new(),
                name: made.name.name.name.clone(),
            }),
            query: generate(&made.query, DialectType::DuckDB).map_err(|e| e.to_string())?,
        }),
        Expression::Raw(_) | Expression::Command(_) => Some(Made::Text),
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

/// The functions a query calls, each by the parts of its name as written: the engine's own, macros, and `k.f()`.
pub fn calls(query: &str) -> Result<Vec<Vec<String>>, String> {
    with_stack(|| {
        let query = parse_one(query, DialectType::DuckDB).map_err(|e| e.to_string())?;
        Ok(query.dfs().filter_map(called).collect())
    })?
}

/// The name of a call by its parts. polyglot reads `<schema>.<macro>(…)` in a value as a method of a column.
fn called(node: &Expression) -> Option<Vec<String>> {
    match node {
        Expression::MethodCall(call) => {
            let on = match &call.this {
                Expression::Column(on) => on.table.iter().chain([&on.name]).collect(),
                _ => Vec::new(),
            };
            Some(
                on.into_iter()
                    .chain([&call.method])
                    .map(|i| i.name.clone())
                    .collect(),
            )
        }
        Expression::Function(call) if call.qualified_name.is_empty() => {
            Some(call.name.split('.').map(str::to_string).collect())
        }
        Expression::Function(call) => {
            Some(call.qualified_name.iter().map(|i| i.name.clone()).collect())
        }
        Expression::AggregateFunction(call) => Some(vec![call.name.clone()]),
        _ => None,
    }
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
