//! Lineage as the ledger keeps it: for an object or one of its columns,
//! what flows into its values and what decides its rows. It is derived
//! from the plan the engine binds, when a view is created or changed and
//! when a statement fills a table.

use std::collections::{BTreeMap, BTreeSet};

use glossdb_engine::{LAKE, Session, quote_text};
use glossdb_plan::lineage::lineage;
use glossdb_plan::{Name, Relation, Source, Statement, Unread, statements};

use crate::admit::FILES;
use crate::catalog::{self, Object};
use crate::ledger::{LEDGER, fact_table};
use crate::refusal::Refusal;
use crate::subject::Subject;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// The source flows into the value.
    Value,
    /// The source decides which rows there are.
    Rows,
}

/// Where an edge comes from.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum From {
    /// A table of the lake, or one of its columns.
    Column(Subject),
    /// A stated fact; a part is none where the query reads it by a
    /// subject or a key that depends on the data.
    Fact {
        subject: Option<String>,
        key: Option<String>,
    },
    /// A table function that is no scan of a lake table.
    Function(String),
    /// A file a view's query names.
    File(String),
    /// A view a view's query names.
    View(Subject),
    /// A macro of the lake a view's query calls, as `<schema>.<name>`.
    Macro(String),
    /// The view whose rows a kept table holds.
    Query(Subject),
    /// The plan was not read down to columns, and why. What the edges
    /// beside this one name is then all at the grain of tables.
    Unread(String),
}

impl From {
    fn kind(&self) -> &'static str {
        match self {
            From::Column(_) => "column",
            From::Fact { .. } => "fact",
            From::Function(_) => "function",
            From::File(_) => "file",
            From::View(_) => "view",
            From::Macro(_) => "macro",
            From::Query(_) => "query",
            From::Unread(_) => "unread",
        }
    }
}

/// One edge: `subject` takes from `from`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Edge {
    pub subject: Subject,
    pub role: Role,
    pub from: From,
}

/// The kinds of edge that come from the bound plan; the others come
/// from what a view's query names as written.
const BOUND: &str = "'column', 'fact', 'function', 'unread'";

fn from_table(table: &Name, column: Option<&str>) -> From {
    let facts = fact_table();
    if *table == facts.table {
        return From::Fact {
            subject: None,
            key: None,
        };
    }
    From::Column(Subject {
        schema: table.schema.clone(),
        object: Some(table.object.clone()),
        column: column.map(str::to_string),
    })
}

fn from_source(source: &Source) -> From {
    match source {
        Source::Column { table, column } => from_table(table, column.as_deref()),
        Source::Fact { subject, key } => From::Fact {
            subject: subject.clone(),
            key: key.clone(),
        },
        Source::Function(name) => From::Function(name.clone()),
    }
}

/// The edges of the rows a planned statement returns or writes, onto
/// `output` with these columns. Where the plan is not read down to
/// columns, the edges name the tables it scans and say so.
pub fn of_rows(
    output: &Subject,
    columns: &[catalog::Column],
    statement: &Statement,
) -> BTreeSet<Edge> {
    let read = match &statement.rows {
        Some(Ok(rows)) => lineage(rows, &fact_table()).and_then(|read| {
            if read.columns.len() == columns.len() {
                Ok(read)
            } else {
                Err(Unread::Layout(format!(
                    "the plan returns {} columns and the catalog names {}",
                    read.columns.len(),
                    columns.len()
                )))
            }
        }),
        Some(Err(unread)) => Err(unread.clone()),
        // a table made without rows
        None => return BTreeSet::new(),
    };
    let mut edges = BTreeSet::new();
    let whole = output.whole();
    match read {
        Ok(read) => {
            for (catalog::Column { name, .. }, column) in columns.iter().zip(&read.columns) {
                for source in &column.value {
                    edges.insert(Edge {
                        subject: whole.with_column(name),
                        role: Role::Value,
                        from: from_source(source),
                    });
                }
            }
            for source in &read.rows {
                edges.insert(Edge {
                    subject: whole.clone(),
                    role: Role::Rows,
                    from: from_source(source),
                });
            }
        }
        Err(unread) => {
            let mut all: Vec<From> = statement
                .reads
                .tables
                .iter()
                .filter(|t| t.catalog == LAKE)
                .map(|t| from_table(t, None))
                .collect();
            all.extend(
                statement
                    .reads
                    .functions
                    .iter()
                    .cloned()
                    .map(From::Function),
            );
            all.push(From::Unread(unread.to_string()));
            for from in all {
                edges.insert(Edge {
                    subject: whole.clone(),
                    role: Role::Value,
                    from,
                });
            }
        }
    }
    edges
}

/// The edges of a view from the plan the engine binds for reading it,
/// onto `output`: the view itself, or the table the server keeps for it.
pub fn of_view(
    session: &Session,
    view: &Subject,
    output: &Subject,
) -> Result<BTreeSet<Edge>, Refusal> {
    let unread = |why: String| {
        BTreeSet::from([Edge {
            subject: output.whole(),
            role: Role::Value,
            from: From::Unread(why),
        }])
    };
    let Some(from) = view.from() else {
        return Ok(BTreeSet::new());
    };
    let columns = catalog::columns(session, view)?;
    let planned = statements(&session.plan(&format!("SELECT * FROM {from}"))?);
    Ok(match planned.as_deref() {
        Ok([statement]) => of_rows(output, &columns, statement),
        Ok(_) => unread("the engine planned the read as none or as several".into()),
        Err(why) => unread(why.to_string()),
    })
}

/// The table or view a query names, under the name the catalog holds:
/// the engine reads a name in any case as the same name.
fn held<'a>(
    objects: &'a BTreeMap<Subject, Object>,
    named: &Subject,
) -> Option<(&'a Subject, &'a Object)> {
    let same = |a: &Option<String>, b: &Option<String>| match (a, b) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        (None, None) => true,
        _ => false,
    };
    objects.get_key_value(named).or_else(|| {
        objects.iter().find(|(held, _)| {
            held.schema.eq_ignore_ascii_case(&named.schema) && same(&held.object, &named.object)
        })
    })
}

/// The edges of a view from what its query names as written: the views
/// it reads, the files, and the macros of the lake it calls. Their
/// subject is the view.
pub fn of_names(
    view: &Subject,
    names: &[Relation],
    calls: &[(String, String)],
    objects: &BTreeMap<Subject, Object>,
    macros: &BTreeSet<(String, String)>,
    schema: &str,
) -> BTreeSet<Edge> {
    let mut edges = BTreeSet::new();
    let mut edge = |from: From| {
        edges.insert(Edge {
            subject: view.clone(),
            role: Role::Value,
            from,
        });
    };
    for named in names {
        match named {
            Relation::Named {
                catalog,
                schema: in_schema,
                name,
            } => {
                // the parsed tree reads the first of three parts as a
                // database: where it is none, it is a tree and the
                // second its part
                let object = if in_schema.is_empty() {
                    Subject::object(schema, name)
                } else if catalog.is_empty() || catalog == LAKE {
                    Subject::object(in_schema, name)
                } else {
                    Subject::object(&format!("{catalog}.{in_schema}"), name)
                };
                match held(objects, &object) {
                    Some((held, found)) if found.view => edge(From::View(held.clone())),
                    Some(_) => {}
                    // a name the catalog does not hold, written without
                    // a schema: a file named in place of a table
                    None if catalog.is_empty() && in_schema.is_empty() => {
                        edge(From::File(name.clone()));
                    }
                    None => {}
                }
            }
            Relation::Function { name, texts } if FILES.contains(&name.as_str()) => {
                if texts.is_empty() {
                    edge(From::File(String::new()));
                }
                for text in texts {
                    edge(From::File(text.clone()));
                }
            }
            Relation::Function { .. } => {}
        }
    }
    for (in_schema, name) in calls {
        let at = if in_schema.is_empty() {
            schema
        } else {
            in_schema
        };
        let called = macros
            .iter()
            .find(|(s, n)| s.eq_ignore_ascii_case(at) && n.eq_ignore_ascii_case(name));
        if let Some((at, name)) = called {
            edge(From::Macro(format!("{at}.{name}")));
        }
    }
    edges
}

/// An edge as the ledger's columns hold it: subject, role, kind,
/// source, key.
pub type Stored = (String, String, String, Option<String>, Option<String>);

/// An edge as the ledger holds it.
pub fn stored(edge: &Edge) -> Stored {
    let (source, key) = match &edge.from {
        From::Column(source) | From::View(source) | From::Query(source) => {
            (Some(source.to_string()), None)
        }
        From::Fact { subject, key } => (subject.clone(), key.clone()),
        From::Function(name) | From::File(name) | From::Macro(name) | From::Unread(name) => {
            (Some(name.clone()), None)
        }
    };
    let role = match edge.role {
        Role::Value => "value",
        Role::Rows => "rows",
    };
    (
        edge.subject.to_string(),
        role.to_string(),
        edge.from.kind().to_string(),
        source,
        key,
    )
}

fn text(value: Option<&str>) -> String {
    value.map_or("NULL".to_string(), quote_text)
}

/// Write edges to the ledger; `query` is the view whose result they
/// describe, none for a table a statement filled.
pub fn store(
    session: &Session,
    edges: &BTreeSet<Edge>,
    query: Option<&Subject>,
) -> Result<(), Refusal> {
    let query = text(query.map(Subject::to_string).as_deref());
    let rows: Vec<String> = edges
        .iter()
        .map(|edge| {
            let subject = &edge.subject;
            let at = match &edge.from {
                From::Column(source) | From::View(source) | From::Query(source) => Some(source),
                _ => None,
            };
            let (written, role, kind, source, key) = stored(edge);
            format!(
                "({}, {}, {}, {}, '{role}', '{kind}', {}, {}, {}, {}, {}, {query}, now())",
                quote_text(&written),
                quote_text(&subject.schema),
                text(subject.object.as_deref()),
                text(subject.column.as_deref()),
                text(source.as_deref()),
                text(at.map(|s| s.schema.as_str())),
                text(at.and_then(|s| s.object.as_deref())),
                text(at.and_then(|s| s.column.as_deref())),
                text(key.as_deref()),
            )
        })
        .collect();
    for chunk in rows.chunks(500) {
        session.run(&format!(
            "INSERT INTO {LAKE}.{LEDGER}.lineage VALUES {}",
            chunk.join(", ")
        ))?;
    }
    Ok(())
}

/// Remove the edges of a view: those from the bound plan, or all.
pub fn forget_view(session: &Session, view: &Subject, bound_only: bool) -> Result<(), Refusal> {
    session.texts(
        &format!(
            "DELETE FROM {LAKE}.{LEDGER}.lineage WHERE query = $view{}",
            if bound_only {
                format!(" AND source_kind IN ({BOUND})")
            } else {
                String::new()
            }
        ),
        &[("view", &view.to_string())],
    )?;
    Ok(())
}

/// Remove the edges a statement left on a table.
pub fn forget_table(session: &Session, table: &Subject) -> Result<(), Refusal> {
    session.texts(
        &format!(
            "DELETE FROM {LAKE}.{LEDGER}.lineage WHERE query IS NULL AND schema_name = $schema \
             AND object_name = $object"
        ),
        &[
            ("schema", &table.schema),
            ("object", table.object.as_deref().unwrap_or("")),
        ],
    )?;
    Ok(())
}

/// What one view reads, at the grain the server needs to know when its
/// result is out of date.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reads {
    /// Tables of the lake.
    pub objects: BTreeSet<Subject>,
    /// Stated facts, by subject and key.
    pub facts: BTreeSet<(String, String)>,
    /// A fact it reads by a subject or a key that depends on the data.
    pub any_fact: bool,
    /// Its plan was not read down to columns.
    pub unread: bool,
    /// Views its query names.
    pub views: BTreeSet<Subject>,
    /// Files its query names.
    pub files: Vec<String>,
    /// Macros of the lake its query calls.
    pub macros: Vec<String>,
    /// It reads the engine's catalog: what tables, views, columns,
    /// comments and macros there are.
    pub catalog: bool,
    /// The tables the server keeps its rows in.
    pub results: BTreeSet<Subject>,
}

/// What the name of each of the engine's functions over its catalog
/// starts with (`duckdb_tables`, `duckdb_columns`, …).
const CATALOG: &str = "duckdb_";

/// The lineage the ledger holds, by the view whose result it describes,
/// and the tables that carry edges of a statement.
#[derive(Debug, Default)]
pub struct Graph {
    pub views: BTreeMap<Subject, Reads>,
    pub filled: BTreeSet<Subject>,
}

impl Graph {
    pub fn load(session: &Session) -> Result<Graph, Refusal> {
        let rows = session.texts(
            &format!(
                "SELECT DISTINCT query, source_kind, source, source_schema, source_object, \
                 source_key, schema_name, object_name FROM {LAKE}.{LEDGER}.lineage"
            ),
            &[],
        )?;
        let mut graph = Graph::default();
        for row in rows {
            let [
                query,
                Some(kind),
                source,
                at_schema,
                at_object,
                key,
                schema,
                object,
            ] = row.as_slice()
            else {
                continue;
            };
            let Some(view) = query.as_deref().and_then(Subject::parse) else {
                if let (Some(schema), Some(object)) = (schema, object) {
                    graph.filled.insert(Subject::object(schema, object));
                }
                continue;
            };
            let reads = graph.views.entry(view).or_default();
            let at = match (at_schema, at_object) {
                (Some(schema), Some(object)) => Some(Subject::object(schema, object)),
                _ => None,
            };
            match (kind.as_str(), at, source, key) {
                ("column", Some(at), _, _) => {
                    reads.objects.insert(at);
                }
                ("view", Some(at), _, _) => {
                    reads.views.insert(at);
                }
                ("query", ..) => {
                    if let (Some(schema), Some(object)) = (schema, object) {
                        reads.results.insert(Subject::object(schema, object));
                    }
                }
                ("fact", _, Some(subject), Some(key)) => {
                    reads.facts.insert((subject.clone(), key.clone()));
                }
                ("fact", ..) => reads.any_fact = true,
                ("file", _, source, _) => reads.files.push(source.clone().unwrap_or_default()),
                ("macro", _, Some(name), _) => reads.macros.push(name.clone()),
                ("function", _, Some(name), _) if name.starts_with(CATALOG) => {
                    reads.catalog = true;
                }
                ("unread", ..) => reads.unread = true,
                _ => {}
            }
        }
        Ok(graph)
    }
}
