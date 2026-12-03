//! DuckDB's bound plan as Rust types: the one place that knows the JSON
//! `json_serialize_plan` writes on the pinned release.

use crate::Unread;
use crate::parsed::{Relation, functions_in, relations_in};
use serde_json::Value;
use std::collections::BTreeSet;

/// A table, a view or a macro of a catalog.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Name {
    pub catalog: String,
    pub schema: String,
    pub object: String,
}

/// What kind of object a statement names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    Table,
    View,
    Schema,
    Macro,
    Other,
}

/// What a statement is, with what it writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// It returns rows and changes nothing.
    Query,
    Insert(Name),
    Update(Name),
    Delete(Name),
    Merge(Name),
    CreateTable(Name),
    CreateView(Name),
    CreateSchema(Name),
    CreateMacro(Name),
    Drop {
        entry: Entry,
        name: Name,
    },
    /// `COMMENT ON`: on the object, or on one of its columns.
    Comment {
        entry: Entry,
        name: Name,
        column: Option<String>,
    },
    /// Any other `ALTER`.
    Alter(Name),
    /// A switch of the engine.
    Set(String),
    /// A statement by the plan's own name for it; this crate has no more
    /// to say about it.
    Other(String),
}

/// One statement of a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub kind: Kind,
    /// The rows a query returns, or the rows an `INSERT` or a `CREATE
    /// TABLE AS` writes. None where the statement has no such rows, or
    /// where they could not be read.
    pub rows: Option<Result<Operator, Unread>>,
    /// What the whole plan reads, whether or not `rows` could be read.
    pub reads: Reads,
    /// For a `CREATE VIEW`: what the view's query names, as written.
    pub names: Vec<Relation>,
    /// For a `CREATE VIEW`: the functions its query calls, as written,
    /// each with the schema it names or an empty one. A macro is one of
    /// these: the bound plan holds its body in its place.
    pub calls: Vec<(String, String)>,
}

/// What a plan reads, at the grain of tables: gathered from every
/// operator of the plan, so it holds where the column lineage does not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reads {
    /// The lake tables it scans.
    pub tables: BTreeSet<Name>,
    /// The table functions it calls that are no scan of a lake table.
    pub functions: BTreeSet<String>,
    /// Operators below the statement's own that return no rows of a
    /// query as this crate knows them.
    pub unknown: BTreeSet<String>,
}

/// How two inputs are joined, by which columns come out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    /// Both sides' columns.
    Both,
    /// The left side's columns: a row stays or goes by the other side.
    Left,
    /// The left side's columns and one that says whether a match exists.
    Mark,
    /// Every row of the left side, with the one row of the right side
    /// that matches it.
    Single,
}

/// A scan of a table of a lake, or a table function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scan {
    /// The lake table; none for a table function that is no scan of one.
    pub table: Option<Name>,
    /// The function that scans.
    pub function: String,
    /// Each column the scan returns: its name, none for a column the
    /// lake adds to every row, and its type.
    pub columns: Vec<(Option<String>, String)>,
}

/// An operator of the plan. Columns are positions in an operator's
/// output; an expression refers to its input's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operator {
    Scan(Scan),
    /// A table function over the rows of its input, as `unnest` of a
    /// list in a subquery: the function's columns, then the input's
    /// columns at `passed`. The input's other columns are what the
    /// function is given.
    Through {
        input: Box<Operator>,
        function: Scan,
        passed: Vec<usize>,
    },
    /// One row with one column and no source.
    Dummy,
    /// Rows the plan itself holds, as a `DESCRIBE` returns them, or no
    /// rows at all, where the engine knows a branch returns none: a
    /// column of each of these types, and no source.
    Held {
        kinds: Vec<String>,
    },
    /// The rows of a `VALUES` list: each row an expression per column
    /// over the input.
    Values {
        input: Box<Operator>,
        rows: Vec<Vec<Expression>>,
        kinds: Vec<String>,
    },
    Projection {
        input: Box<Operator>,
        columns: Vec<Expression>,
    },
    Filter {
        input: Box<Operator>,
        predicates: Vec<Expression>,
        kept: Vec<usize>,
    },
    Limit {
        input: Box<Operator>,
    },
    Order {
        input: Box<Operator>,
        by: Vec<Expression>,
        kept: Vec<usize>,
    },
    Distinct {
        input: Box<Operator>,
        on: Vec<Expression>,
    },
    Aggregate {
        input: Box<Operator>,
        groups: Vec<Expression>,
        aggregates: Vec<Expression>,
    },
    Cross {
        left: Box<Operator>,
        right: Box<Operator>,
    },
    Join {
        left: Box<Operator>,
        right: Box<Operator>,
        join: Join,
        /// Each condition: an expression over the left, one over the right.
        on: Vec<(Expression, Expression)>,
        left_kept: Vec<usize>,
        right_kept: Vec<usize>,
    },
    /// A join on a condition that compares no two sides, as a function
    /// of both (`starts_with(a.x, b.y)`) or an `OR`: one expression over
    /// the left side's columns followed by the right side's.
    JoinOn {
        left: Box<Operator>,
        right: Box<Operator>,
        join: Join,
        condition: Expression,
        left_kept: Vec<usize>,
        right_kept: Vec<usize>,
    },
    Union {
        inputs: Vec<Operator>,
    },
    Unnest {
        input: Box<Operator>,
        lists: Vec<Expression>,
    },
    /// The input's columns, and one more per window function.
    Window {
        input: Box<Operator>,
        functions: Vec<Expression>,
    },
    /// A common table expression: its definition, and the query that
    /// refers to it by `index`.
    Cte {
        index: u64,
        definition: Box<Operator>,
        query: Box<Operator>,
    },
    CteRef {
        index: u64,
        width: usize,
    },
    /// A recursive common table expression: the rows it starts from, and
    /// the step that reads the expression itself, by `index`.
    Recursive {
        index: u64,
        start: Box<Operator>,
        step: Box<Operator>,
    },
}

/// How an expression combines its inputs, as far as lineage asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Equal,
    Cast,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expression {
    /// Column `index` of the input, of this type.
    Column { index: usize, kind: String },
    /// Column `index` of the operator below that the plan numbers
    /// `table`: a reference the engine left by name of its operator.
    /// [`operator`] turns it into a `Column` where the operator is the
    /// input; one that stays is not read.
    Bound {
        table: u64,
        index: usize,
        kind: String,
    },
    /// A constant; its text where it is one.
    Constant(Option<String>),
    Call {
        op: Op,
        kind: String,
        inputs: Vec<Expression>,
    },
    /// A lambda: inside it a reference counts the lambda's parameters,
    /// so only what it captures comes from the input.
    Lambda {
        kind: String,
        captures: Vec<Expression>,
    },
}

impl Expression {
    /// The type the expression returns; empty where the plan gives none.
    pub fn kind(&self) -> &str {
        match self {
            Expression::Column { kind, .. }
            | Expression::Bound { kind, .. }
            | Expression::Call { kind, .. }
            | Expression::Lambda { kind, .. } => kind,
            Expression::Constant(_) => "",
        }
    }
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn kind_of(v: &Value) -> String {
    v.get("return_type")
        .map(|t| text(t, "id").to_string())
        .unwrap_or_default()
}

fn kinds(v: &Value, key: &str) -> Vec<String> {
    list(v, key)
        .iter()
        .map(|t| text(t, "id").to_string())
        .collect()
}

fn positions(v: &Value, key: &str) -> Result<Vec<usize>, Unread> {
    list(v, key)
        .iter()
        .map(|i| {
            i.as_u64()
                .and_then(|i| usize::try_from(i).ok())
                .ok_or_else(|| Unread::Layout(format!("`{key}` holds no position")))
        })
        .collect()
}

/// Every expression directly under `v`: `v` itself, or what the wrappers
/// around expressions hold (a case's branches, an order, a list).
fn expressions(v: &Value, out: &mut Vec<Expression>) -> Result<(), Unread> {
    match v {
        Value::Array(items) => items.iter().try_for_each(|i| expressions(i, out)),
        Value::Object(fields) if fields.contains_key("expression_class") => {
            out.push(expression(v)?);
            Ok(())
        }
        Value::Object(fields) => fields.values().try_for_each(|f| expressions(f, out)),
        _ => Ok(()),
    }
}

fn expression_list(v: &Value) -> Result<Vec<Expression>, Unread> {
    let mut out = Vec::new();
    expressions(v, &mut out)?;
    Ok(out)
}

fn one(v: &Value, what: &str) -> Result<Expression, Unread> {
    match expression_list(v)?.as_mut_slice() {
        [only] => Ok(only.clone()),
        other => Err(Unread::Layout(format!(
            "{what} holds {} expressions",
            other.len()
        ))),
    }
}

/// The fields of an expression that hold no expression of the input.
const NOT_INPUTS: &[&str] = &["return_type", "function_data", "arguments", "qname"];

fn expression(v: &Value) -> Result<Expression, Unread> {
    let kind = kind_of(v);
    match text(v, "expression_class") {
        "BOUND_REF" => v
            .get("index")
            .and_then(Value::as_u64)
            .and_then(|i| usize::try_from(i).ok())
            .map(|index| Expression::Column { index, kind })
            .ok_or_else(|| Unread::Layout("a column reference without a position".into())),
        "BOUND_COLUMN_REF" => {
            let binding = &v["binding"];
            let part = |key: &str| binding.get(key).and_then(Value::as_u64);
            match (part("table_index"), part("column_index")) {
                (Some(table), Some(index)) => Ok(Expression::Bound {
                    table,
                    index: usize::try_from(index)
                        .map_err(|_| Unread::Layout("a column past what is counted".into()))?,
                    kind,
                }),
                _ => Err(Unread::Layout(
                    "a column reference without its operator".into(),
                )),
            }
        }
        "BOUND_CONSTANT" => Ok(Expression::Constant(
            v.get("value")
                .and_then(|c| c.get("value"))
                .and_then(Value::as_str)
                .map(str::to_string),
        )),
        "BOUND_LAMBDA" => Ok(Expression::Lambda {
            kind,
            captures: v
                .get("captures")
                .map(expression_list)
                .transpose()?
                .unwrap_or_default(),
        }),
        "BOUND_FUNCTION" | "BOUND_OPERATOR" | "BOUND_CASE" | "BOUND_CONJUNCTION"
        | "BOUND_AGGREGATE" | "BOUND_UNNEST" | "BOUND_CAST" | "BOUND_COMPARISON"
        | "BOUND_BETWEEN" | "BOUND_WINDOW" => {
            let mut inputs = Vec::new();
            if let Value::Object(fields) = v {
                for (key, field) in fields {
                    if !NOT_INPUTS.contains(&key.as_str()) {
                        expressions(field, &mut inputs)?;
                    }
                }
            }
            let op = match text(v, "type") {
                "COMPARE_EQUAL" => Op::Equal,
                "OPERATOR_CAST" => Op::Cast,
                _ => Op::Other,
            };
            Ok(Expression::Call { op, kind, inputs })
        }
        other => Err(Unread::Expression(other.to_string())),
    }
}

/// The operators whose output is numbered as a whole: column `i` of
/// such an operator is its output's column `i`.
const NUMBERED: &[&str] = &[
    "LOGICAL_PROJECTION",
    "LOGICAL_CTE_REF",
    "LOGICAL_RECURSIVE_CTE",
    "LOGICAL_DUMMY_SCAN",
];

/// Turn the references to the operator `input`, where they name it by
/// its number, into positions of its output.
fn positioned(e: &mut Expression, input: &Value) {
    match e {
        Expression::Bound { table, index, kind } => {
            let numbered = NUMBERED.contains(&text(input, "type"))
                && input.get("table_index").and_then(Value::as_u64) == Some(*table);
            if numbered {
                *e = Expression::Column {
                    index: *index,
                    kind: std::mem::take(kind),
                };
            }
        }
        Expression::Call { inputs, .. } => inputs.iter_mut().for_each(|i| positioned(i, input)),
        Expression::Lambda { captures, .. } => {
            captures.iter_mut().for_each(|c| positioned(c, input));
        }
        Expression::Column { .. } | Expression::Constant(_) => {}
    }
}

/// The parts a tree of the lake has beside its tables: schemas inside a
/// top-level schema, one for the steps and one for the checks. No table
/// bears one of these names.
pub const PARTS: [&str; 2] = ["_build", "_checks"];

/// A name as the plan writes it: the catalog, the schema, which is a
/// top-level schema or one of its parts (`s` or `s._build`), and the
/// object. A name that ends in a schema names the schema itself.
fn name(v: &Value) -> Result<Name, Unread> {
    // a schema is named with an empty name in the object's place
    let mut path: Vec<&str> = list(&v["qualified_name"], "path")
        .iter()
        .map(|part| part.as_str().unwrap_or(""))
        .collect();
    while path.len() > 2 && path.last() == Some(&"") {
        path.pop();
    }
    let (catalog, rest) = match path.as_slice() {
        [catalog, rest @ ..] if (1..=3).contains(&rest.len()) => (*catalog, rest),
        other => return Err(Unread::Layout(format!("a name of {} parts", other.len()))),
    };
    // a schema whose own name ends like a part would read as that part
    // of another schema
    if let Some(part) = PARTS.iter().find(|part| {
        rest[0]
            .strip_suffix(*part)
            .is_some_and(|tree| tree.ends_with('.'))
    }) {
        return Err(Unread::Layout(format!(
            "a schema named \"{}\": a name that ends in .{part} is the part {part} of a schema",
            rest[0]
        )));
    }
    let in_part = rest.len() >= 2 && PARTS.contains(&rest[1]);
    let (schema, object) = match (rest, in_part) {
        ([schema], _) => ((*schema).to_string(), ""),
        ([schema, part], true) => (format!("{schema}.{part}"), ""),
        ([schema, object], false) => ((*schema).to_string(), *object),
        ([schema, part, object], true) => (format!("{schema}.{part}"), *object),
        // deeper than a part, or inside a schema that is no part: the
        // last name stands as the object, and the layout's rule refuses
        ([schema, .., last], _) => ((*schema).to_string(), *last),
        ([], _) => return Err(Unread::Layout("a name without a schema".into())),
    };
    Ok(Name {
        catalog: catalog.to_string(),
        schema,
        object: object.to_string(),
    })
}

fn entry(kind: &str) -> Entry {
    match kind {
        "TABLE_ENTRY" => Entry::Table,
        "VIEW_ENTRY" => Entry::View,
        "SCHEMA_ENTRY" => Entry::Schema,
        "MACRO_ENTRY" | "TABLE_MACRO_ENTRY" => Entry::Macro,
        _ => Entry::Other,
    }
}

fn scan(node: &Value) -> Result<Scan, Unread> {
    let function = list(&node["qname"], "path")
        .last()
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let data = &node["function_data"];
    let table = (function == "ducklake_scan")
        .then(|| name(data))
        .transpose()?;
    let names = list(node, "names");
    let kinds = list(node, "returned_types");
    let read: Vec<(Option<String>, String)> = list(node, "column_indexes")
        .iter()
        .map(|c| {
            let index = c
                .get("index")
                .and_then(Value::as_u64)
                .and_then(|i| usize::try_from(i).ok());
            (
                index
                    .and_then(|i| names.get(i))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                index
                    .and_then(|i| kinds.get(i))
                    .map(|t| text(t, "id").to_string())
                    .unwrap_or_default(),
            )
        })
        .collect();
    let projected = positions(node, "projection_ids")?;
    let columns = if projected.is_empty() {
        read
    } else {
        projected
            .iter()
            .map(|&i| {
                read.get(i)
                    .cloned()
                    .ok_or_else(|| Unread::Layout("a scan projects past its columns".into()))
            })
            .collect::<Result<_, _>>()?
    };
    Ok(Scan {
        table,
        function,
        columns,
    })
}

/// What a join keeps of its two sides, by its type.
fn join(node: &Value) -> Result<Join, Unread> {
    Ok(match text(node, "join_type") {
        "INNER" | "LEFT" | "RIGHT" | "OUTER" | "FULL" => Join::Both,
        "SEMI" | "ANTI" => Join::Left,
        "MARK" => Join::Mark,
        "SINGLE" => Join::Single,
        other => return Err(Unread::Operator(format!("a {other} join"))),
    })
}

/// A join of two sides: on conditions that each compare the two, or on
/// one condition over both.
fn joined(node: &Value, left: Box<Operator>, right: Box<Operator>) -> Result<Operator, Unread> {
    let join = join(node)?;
    let left_kept = positions(node, "left_projection_map")?;
    let right_kept = positions(node, "right_projection_map")?;
    if text(node, "type") == "LOGICAL_ANY_JOIN" {
        return Ok(Operator::JoinOn {
            left,
            right,
            join,
            condition: one(&node["condition"], "a join's condition")?,
            left_kept,
            right_kept,
        });
    }
    Ok(Operator::Join {
        left,
        right,
        join,
        on: list(node, "conditions")
            .iter()
            .map(|c| {
                Ok((
                    one(&c["left"], "a join's left side")?,
                    one(&c["right"], "a join's right side")?,
                ))
            })
            .collect::<Result<_, Unread>>()?,
        left_kept,
        right_kept,
    })
}

fn operator(node: &Value) -> Result<Operator, Unread> {
    let kind = text(node, "type");
    let children = list(node, "children");
    let arity = match kind {
        "LOGICAL_GET" if children.len() == 1 => Some(1),
        "LOGICAL_GET"
        | "LOGICAL_DUMMY_SCAN"
        | "LOGICAL_CTE_REF"
        | "LOGICAL_CHUNK_GET"
        | "LOGICAL_EMPTY_RESULT" => Some(0),
        "LOGICAL_CROSS_PRODUCT"
        | "LOGICAL_COMPARISON_JOIN"
        | "LOGICAL_ANY_JOIN"
        | "LOGICAL_MATERIALIZED_CTE"
        | "LOGICAL_RECURSIVE_CTE" => Some(2),
        "LOGICAL_UNION" => None,
        _ => Some(1),
    };
    if arity.is_some_and(|n| n != children.len()) {
        return Err(Unread::Layout(format!(
            "{kind} with {} children",
            children.len()
        )));
    }
    let child = |i: usize| operator(&children[i]).map(Box::new);
    let index = |key: &str| {
        node.get(key)
            .and_then(Value::as_u64)
            .ok_or_else(|| Unread::Layout(format!("{kind} without `{key}`")))
    };
    Ok(match kind {
        "LOGICAL_GET" if children.len() == 1 => {
            if !list(node, "projection_ids").is_empty() {
                return Err(Unread::Layout(
                    "a table function over rows that projects its columns".into(),
                ));
            }
            Operator::Through {
                input: child(0)?,
                function: scan(node)?,
                passed: positions(node, "projected_input")?,
            }
        }
        "LOGICAL_GET" => Operator::Scan(scan(node)?),
        "LOGICAL_DUMMY_SCAN" => Operator::Dummy,
        "LOGICAL_CHUNK_GET" => Operator::Held {
            kinds: kinds(node, "chunk_types"),
        },
        "LOGICAL_EMPTY_RESULT" => Operator::Held {
            kinds: kinds(node, "return_types"),
        },
        "LOGICAL_EXPRESSION_GET" => Operator::Values {
            input: child(0)?,
            rows: list(node, "expressions")
                .iter()
                .map(expression_list)
                .collect::<Result<_, _>>()?,
            kinds: kinds(node, "expr_types"),
        },
        "LOGICAL_PROJECTION" => {
            let mut columns = expression_list(&node["expressions"])?;
            columns.iter_mut().for_each(|c| positioned(c, &children[0]));
            Operator::Projection {
                input: child(0)?,
                columns,
            }
        }
        "LOGICAL_FILTER" => Operator::Filter {
            input: child(0)?,
            predicates: expression_list(&node["expressions"])?,
            kept: positions(node, "projection_map")?,
        },
        "LOGICAL_LIMIT" => Operator::Limit { input: child(0)? },
        "LOGICAL_ORDER_BY" => Operator::Order {
            input: child(0)?,
            by: expression_list(&node["orders"])?,
            kept: positions(node, "projections")?,
        },
        "LOGICAL_DISTINCT" => Operator::Distinct {
            input: child(0)?,
            on: expression_list(&node["distinct_targets"])?,
        },
        "LOGICAL_AGGREGATE_AND_GROUP_BY" => {
            if !list(node, "grouping_functions").is_empty() {
                return Err(Unread::Operator(
                    "an aggregate with grouping functions".into(),
                ));
            }
            Operator::Aggregate {
                input: child(0)?,
                groups: expression_list(&node["groups"])?,
                aggregates: expression_list(&node["expressions"])?,
            }
        }
        "LOGICAL_CROSS_PRODUCT" => Operator::Cross {
            left: child(0)?,
            right: child(1)?,
        },
        "LOGICAL_ANY_JOIN" | "LOGICAL_COMPARISON_JOIN" => joined(node, child(0)?, child(1)?)?,
        "LOGICAL_UNION" => {
            if children.is_empty() {
                return Err(Unread::Layout("a union without children".into()));
            }
            Operator::Union {
                inputs: children.iter().map(operator).collect::<Result<_, _>>()?,
            }
        }
        "LOGICAL_UNNEST" => Operator::Unnest {
            input: child(0)?,
            lists: expression_list(&node["expressions"])?,
        },
        "LOGICAL_WINDOW" => Operator::Window {
            input: child(0)?,
            functions: expression_list(&node["expressions"])?,
        },
        "LOGICAL_MATERIALIZED_CTE" => Operator::Cte {
            index: index("table_index")?,
            definition: child(0)?,
            query: child(1)?,
        },
        "LOGICAL_RECURSIVE_CTE" => Operator::Recursive {
            index: index("table_index")?,
            start: child(0)?,
            step: child(1)?,
        },
        "LOGICAL_CTE_REF" => Operator::CteRef {
            index: index("cte_index")?,
            width: list(node, "bound_columns").len(),
        },
        other => return Err(Unread::Operator(other.to_string())),
    })
}

/// The operators that return rows and change nothing: a plan that
/// starts with one is a query, whether or not this crate reads all of
/// it.
const RELATIONAL: &[&str] = &[
    "LOGICAL_PROJECTION",
    "LOGICAL_FILTER",
    "LOGICAL_AGGREGATE_AND_GROUP_BY",
    "LOGICAL_WINDOW",
    "LOGICAL_UNNEST",
    "LOGICAL_LIMIT",
    "LOGICAL_ORDER_BY",
    "LOGICAL_TOP_N",
    "LOGICAL_DISTINCT",
    "LOGICAL_SAMPLE",
    "LOGICAL_PIVOT",
    "LOGICAL_GET",
    "LOGICAL_DUMMY_SCAN",
    "LOGICAL_EMPTY_RESULT",
    "LOGICAL_EXPRESSION_GET",
    "LOGICAL_CTE_REF",
    "LOGICAL_MATERIALIZED_CTE",
    "LOGICAL_RECURSIVE_CTE",
    "LOGICAL_CROSS_PRODUCT",
    "LOGICAL_COMPARISON_JOIN",
    "LOGICAL_ANY_JOIN",
    "LOGICAL_ASOF_JOIN",
    "LOGICAL_DELIM_JOIN",
    "LOGICAL_POSITIONAL_JOIN",
    "LOGICAL_UNION",
    "LOGICAL_EXCEPT",
    "LOGICAL_INTERSECT",
];

/// Operators that hold rows without reading anything: the rows of a
/// `VALUES` list or of a `DESCRIBE`.
const HOLDS_ROWS: &[&str] = &["LOGICAL_CHUNK_GET"];

fn reads(v: &Value, top: bool, out: &mut Reads) -> Result<(), Unread> {
    match v {
        Value::Array(items) => items.iter().try_for_each(|i| reads(i, false, out)),
        Value::Object(fields) => {
            match text(v, "type") {
                "LOGICAL_GET" => {
                    let found = scan(v)?;
                    match found.table {
                        Some(table) => out.tables.insert(table),
                        None => out.functions.insert(found.function),
                    };
                }
                kind if kind.starts_with("LOGICAL_")
                    && !top
                    && !RELATIONAL.contains(&kind)
                    && !HOLDS_ROWS.contains(&kind) =>
                {
                    out.unknown.insert(kind.to_string());
                }
                _ => {}
            }
            fields.values().try_for_each(|f| reads(f, false, out))
        }
        _ => Ok(()),
    }
}

fn statement(plan: &Value) -> Result<Statement, Unread> {
    let children = list(plan, "children");
    let written = || children.first().map(operator);
    let (kind, rows) = match text(plan, "type") {
        "LOGICAL_INSERT" => (Kind::Insert(name(&plan["table_info"])?), written()),
        "LOGICAL_UPDATE" => (Kind::Update(name(&plan["table_info"])?), None),
        "LOGICAL_DELETE" => (Kind::Delete(name(&plan["table_info"])?), None),
        "LOGICAL_MERGE_INTO" => (Kind::Merge(name(&plan["table_info"])?), None),
        "LOGICAL_CREATE_TABLE" => (Kind::CreateTable(name(&plan["info"])?), written()),
        "LOGICAL_CREATE_VIEW" => (Kind::CreateView(name(&plan["info"])?), None),
        "LOGICAL_CREATE_SCHEMA" => (Kind::CreateSchema(name(&plan["info"])?), None),
        "LOGICAL_CREATE_MACRO" => (Kind::CreateMacro(name(&plan["info"])?), None),
        "LOGICAL_DROP" => (
            Kind::Drop {
                entry: entry(text(&plan["info"], "type")),
                name: name(&plan["info"])?,
            },
            None,
        ),
        "LOGICAL_ALTER" => {
            let info = &plan["info"];
            let on = name(info)?;
            let kind = match text(info, "type") {
                "SET_COMMENT" => Kind::Comment {
                    entry: entry(text(info, "entry_catalog_type")),
                    name: on,
                    column: None,
                },
                "SET_COLUMN_COMMENT" => Kind::Comment {
                    entry: entry(text(info, "catalog_entry_type")),
                    name: on,
                    column: Some(text(info, "column_name").to_string()),
                },
                _ => Kind::Alter(on),
            };
            (kind, None)
        }
        "LOGICAL_SET" => (Kind::Set(text(plan, "name").to_string()), None),
        kind if RELATIONAL.contains(&kind) => (Kind::Query, Some(operator(plan))),
        other => (Kind::Other(other.to_string()), None),
    };
    let mut read = Reads::default();
    reads(plan, true, &mut read)?;
    let (names, calls) = match kind {
        Kind::CreateView(_) => (
            relations_in(&plan["info"]["query"]),
            functions_in(&plan["info"]["query"]),
        ),
        _ => (Vec::new(), Vec::new()),
    };
    Ok(Statement {
        kind,
        rows,
        reads: read,
        names,
        calls,
    })
}

/// The statements of one `json_serialize_plan` result.
pub fn statements(value: &Value) -> Result<Vec<Statement>, Unread> {
    if value.get("error").and_then(Value::as_bool) != Some(false) {
        return Err(crate::refused_by_engine(
            value,
            "neither plans nor an error",
        ));
    }
    list(value, "plans").iter().map(statement).collect()
}
