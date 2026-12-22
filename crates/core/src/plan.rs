//! A view's columns, followed through the engine's own plan of its query (`json_serialize_plan`): for each the columns
//! of the tables its value is made from, and the columns that decide which rows there are. The plan is bound and not
//! optimised: every name is resolved, macros and stars are replaced by what they stand for, and an expression refers
//! to a column by its position among those of the operator below.
//!
//! The text is read as a stream: of an expression only the positions it refers to are kept, the rest is passed over.

use std::collections::{BTreeSet, HashMap};

use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};

/// A scan can supply rows (None) without reading a column. Some("*") is a real column.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct Source {
    needs: Vec<String>,
    in_column: Option<String>,
}
type Sources = BTreeSet<Source>;

/// What a query gives: per output column what its value is made from, and what decides its rows.
#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Lineage {
    columns: Vec<Sources>,
    rows: Sources,
}

/// Keep every recognized scan even if an operator above it cannot be followed column by column.
pub fn read(
    plan: &str,
    width: usize,
    scans: &mut BTreeSet<Vec<String>>,
) -> Result<Lineage, String> {
    let mut text = serde_json::Deserializer::from_str(plan);
    // a sum of a few hundred terms is nested that deep; the stack is the caller's (model.rs)
    text.disable_recursion_limit();
    let answer =
        Answer::deserialize(&mut text).map_err(|e| format!("the plan cannot be parsed: {e}"))?;
    match answer.plans.first() {
        _ if answer.error => Err(answer.error_message),
        Some(top) => {
            let mut pending = vec![top];
            while let Some(op) = pending.pop() {
                if let Ok(Some(name)) = op.scan() {
                    scans.insert(name.to_vec());
                }
                pending.extend(&op.children);
            }
            let lineage = follow(top, &HashMap::new())?;
            if lineage.columns.len() != width {
                return Err("the plan has a different number of columns than the view".into());
            }
            Ok(lineage)
        }
        None => Err("DuckDB returned no plan".into()),
    }
}

#[derive(Deserialize)]
struct Answer {
    error: bool,
    #[serde(default)]
    error_message: String,
    #[serde(default)]
    plans: Vec<Operator>,
}

/// An operator of the plan, with the fields of all kinds that matter here.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Operator {
    #[serde(rename = "type")]
    kind: String,
    children: Vec<Operator>,
    table_index: Option<u64>,
    cte_index: Option<u64>,
    union_all: bool,
    setop_all: bool,
    function_data: Option<Table>,
    qname: Path,
    names: Vec<String>,
    column_indexes: Vec<Index>,
    projection_ids: Vec<usize>,
    projected_input: Vec<usize>,
    parameters: References,
    expressions: References,
    projection_map: Vec<usize>,
    groups: References,
    grouping_functions: Vec<IgnoredAny>,
    join_type: String,
    condition: References,
    predicate: References,
    conditions: Vec<Condition>,
    left_projection_map: Vec<usize>,
    right_projection_map: Vec<usize>,
    distinct_targets: References,
    order_by: References,
    orders: References,
    expr_types: Vec<IgnoredAny>,
    return_types: Vec<IgnoredAny>,
}
#[derive(Deserialize, Default)]
struct Path {
    path: Vec<String>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Table {
    qualified_name: Option<Path>,
}
#[derive(Deserialize)]
struct Index {
    index: u64,
}
/// A join's condition: an expression over the left side compared with one over the right; without a right one, any
/// expression over both.
#[derive(Deserialize)]
struct Condition {
    left: References,
    right: Option<References>,
}

/// One reference of an expression to a column below: by position, or by the number of the operator and the position.
#[derive(Debug, Clone, PartialEq)]
enum Reference {
    At(u64),
    Of(u64, u64),
}
/// What an expression refers to; of a list also what each of its members does.
#[derive(Debug, Default, Clone, PartialEq)]
struct References {
    own: Vec<Reference>,
    each: Vec<References>,
}

#[derive(Deserialize)]
struct Binding {
    table_index: u64,
    column_index: u64,
}

impl<'de> Deserialize<'de> for References {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(Expression)
    }
}
struct Expression;
impl<'de> Visitor<'de> for Expression {
    type Value = References;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("an expression of a plan")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<References, A::Error> {
        let mut found = References::default();
        // JSON fields have no order. Select the relevant children only after seeing the class.
        let mut class = String::new();
        let mut index = None;
        let mut binding = None;
        let mut children = References::default();
        let mut captures = References::default();
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "expression_class" => class = map.next_value()?,
                "index" => index = Some(map.next_value::<&serde_json::value::RawValue>()?),
                "binding" => binding = Some(map.next_value::<&serde_json::value::RawValue>()?),
                "children" => children = map.next_value()?,
                "captures" => captures = map.next_value()?,
                "return_type" | "function_data" => {
                    map.next_value::<IgnoredAny>()?;
                }
                _ => found.own.extend(map.next_value::<References>()?.all()),
            }
        }
        use serde::de::Error as _;
        found.own = match class.as_str() {
            "BOUND_REF" => {
                let value = index.ok_or_else(|| A::Error::missing_field("index"))?;
                vec![Reference::At(
                    serde_json::from_str(value.get()).map_err(A::Error::custom)?,
                )]
            }
            "BOUND_COLUMN_REF" => {
                let value = binding.ok_or_else(|| A::Error::missing_field("binding"))?;
                let b: Binding = serde_json::from_str(value.get()).map_err(A::Error::custom)?;
                vec![Reference::Of(b.table_index, b.column_index)]
            }
            "BOUND_FUNCTION" => children.all(),
            "BOUND_LAMBDA" => captures.all(),
            _ => {
                found.own.extend(children.all());
                found.own.extend(captures.all());
                found.own
            }
        };
        Ok(found)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<References, A::Error> {
        let mut found = References::default();
        while let Some(member) = seq.next_element()? {
            found.each.push(member);
        }
        Ok(found)
    }
    fn visit_bool<E>(self, _: bool) -> Result<References, E> {
        Ok(References::default())
    }
    fn visit_i64<E>(self, _: i64) -> Result<References, E> {
        Ok(References::default())
    }
    fn visit_u64<E>(self, _: u64) -> Result<References, E> {
        Ok(References::default())
    }
    fn visit_f64<E>(self, _: f64) -> Result<References, E> {
        Ok(References::default())
    }
    fn visit_str<E>(self, _: &str) -> Result<References, E> {
        Ok(References::default())
    }
    fn visit_unit<E>(self) -> Result<References, E> {
        Ok(References::default())
    }
}
impl References {
    fn all(self) -> Vec<Reference> {
        let mut all = self.own;
        all.extend(self.each.into_iter().flat_map(References::all));
        all
    }
    /// The sources of all of it, given the operator below.
    fn over(&self, below: &Below) -> Result<Sources, String> {
        let mut found = Sources::new();
        for reference in &self.own {
            let at = match *reference {
                Reference::At(at) => at,
                Reference::Of(table, at) if Some(table) == below.number => at,
                Reference::Of(..) => {
                    return Err(
                        "an expression references a column of an operator that is not its child"
                            .into(),
                    );
                }
            };
            let column = usize::try_from(at)
                .ok()
                .and_then(|at| below.columns.get(at));
            found.extend(
                column
                    .ok_or("a column reference is out of range")?
                    .iter()
                    .cloned(),
            );
        }
        for member in &self.each {
            found.extend(member.over(below)?);
        }
        Ok(found)
    }
    /// The sources of each member.
    fn each_over(&self, below: &Below) -> Result<Vec<Sources>, String> {
        self.each.iter().map(|e| e.over(below)).collect()
    }
}

/// The columns an expression's positions mean, and the number of the operator they are of.
struct Below<'a> {
    columns: &'a [Sources],
    number: Option<u64>,
}

/// The columns at the positions a map names; an empty map keeps them all.
fn kept(columns: Vec<Sources>, map: &[usize]) -> Result<Vec<Sources>, String> {
    if map.is_empty() {
        return Ok(columns);
    }
    let at = |i: &usize| columns.get(*i).cloned();
    let kept: Option<Vec<_>> = map.iter().map(at).collect();
    kept.ok_or_else(|| "a column reference is out of range".into())
}
fn union<'a>(of: impl IntoIterator<Item = &'a Sources>) -> Sources {
    of.into_iter().flatten().cloned().collect()
}

type With = HashMap<u64, Lineage>;

fn follow(op: &Operator, with: &With) -> Result<Lineage, String> {
    let kind = op.kind.strip_prefix("LOGICAL_").unwrap_or(&op.kind);
    match (kind, op.children.as_slice()) {
        ("CTE_REF", _) => {
            let of = op.cte_index.and_then(|i| with.get(&i)).cloned();
            return of.ok_or_else(|| "a reference to a CTE that is not defined".into());
        }
        ("MATERIALIZED_CTE" | "RECURSIVE_CTE", [first, then]) => {
            return follow_with(op, kind == "RECURSIVE_CTE", first, then, with);
        }
        _ => {}
    }
    let mut below = op
        .children
        .iter()
        .map(|c| follow(c, with))
        .collect::<Result<Vec<_>, _>>()?;
    if kind.ends_with("_JOIN") && kind != "POSITIONAL_JOIN" {
        return match (below.pop(), below.pop()) {
            (Some(right), Some(left)) => join(op, left, right),
            _ => Err("a join with fewer than two inputs".into()),
        };
    }
    if matches!(kind, "UNION" | "EXCEPT" | "INTERSECT") {
        return set_operation(&below, kind == "UNION" && op.setop_all);
    }
    let mut rows = union(below.iter().map(|b| &b.rows));
    let columns: Vec<Sources> = below.into_iter().flat_map(|b| b.columns).collect();
    let under = Below {
        columns: &columns,
        number: match op.children.as_slice() {
            [one] => one.table_index,
            _ => None,
        },
    };
    let done = |columns, rows| Ok(Lineage { columns, rows });
    match kind {
        "GET" => get(op, &under, rows),
        "PROJECTION" => done(op.expressions.each_over(&under)?, rows),
        "FILTER" => {
            rows.extend(op.expressions.over(&under)?);
            done(kept(columns, &op.projection_map)?, rows)
        }
        "AGGREGATE_AND_GROUP_BY" => {
            let mut given = op.groups.each_over(&under)?;
            let groups = union(&given);
            given.extend(made_of(op.expressions.each_over(&under)?, &rows));
            given.extend(op.grouping_functions.iter().map(|_| groups.clone()));
            rows.extend(groups);
            done(given, rows)
        }
        "DISTINCT" => {
            rows.extend(op.distinct_targets.over(&under)?);
            rows.extend(op.order_by.over(&under)?);
            done(columns, rows)
        }
        // an order decides which rows a LIMIT above takes, also one in a view that reads this one
        "ORDER_BY" => {
            rows.extend(op.orders.over(&under)?);
            done(kept(columns, &op.projection_map)?, rows)
        }
        "TOP_N" => {
            rows.extend(op.orders.over(&under)?);
            done(columns, rows)
        }
        "LIMIT" | "CROSS_PRODUCT" | "POSITIONAL_JOIN" | "SAMPLE" => done(columns, rows),
        "WINDOW" => {
            let made = made_of(op.expressions.each_over(&under)?, &rows);
            done([columns, made].concat(), rows)
        }
        "UNNEST" => {
            let made = op.expressions.each_over(&under)?;
            rows.extend(union(&made));
            done([columns, made].concat(), rows)
        }
        // VALUES: a list of rows, each a list of expressions
        "EXPRESSION_GET" => {
            let mut given = vec![Sources::new(); op.expr_types.len()];
            for row in &op.expressions.each {
                for (column, value) in given.iter_mut().zip(&row.each) {
                    column.extend(value.over(&under)?);
                }
            }
            done(given, rows)
        }
        "DUMMY_SCAN" => done(vec![Sources::new()], rows),
        "EMPTY_RESULT" => done(vec![Sources::new(); op.return_types.len()], rows),
        _ => Err(format!(
            "the plan contains an operator that the server does not support: {kind}"
        )),
    }
}

/// What is worked out over many rows and refers to no column (`count(*)`) is made from what decides those rows.
fn made_of(mut made: Vec<Sources>, rows: &Sources) -> Vec<Sources> {
    for column in made.iter_mut().filter(|c| c.is_empty()) {
        column.clone_from(rows);
    }
    made
}

/// A `WITH`: what it gives is read once and stands where it is named. A recursive one adds to itself until nothing new comes.
fn follow_with(
    op: &Operator,
    recursive: bool,
    first: &Operator,
    then: &Operator,
    with: &With,
) -> Result<Lineage, String> {
    let number = op.table_index.ok_or("a CTE without a table index")?;
    let mut given = follow(first, with)?;
    let mut inside = with.clone();
    loop {
        inside.insert(number, given.clone());
        let read = follow(then, &inside)?;
        if !recursive {
            return Ok(read);
        }
        let mut next = given.clone();
        for (column, more) in next.columns.iter_mut().zip(read.columns) {
            column.extend(more);
        }
        next.rows.extend(read.rows);
        if !op.union_all {
            next.rows.extend(union(&next.columns));
        }
        if next == given {
            return Ok(given);
        }
        given = next;
    }
}

impl Operator {
    fn scan(&self) -> Result<Option<&[String]>, String> {
        if !matches!(
            self.qname.path.last().map(String::as_str),
            Some("ducklake_scan" | "seq_scan")
        ) {
            return Ok(None);
        }
        let name = self
            .function_data
            .as_ref()
            .and_then(|t| t.qualified_name.as_ref())
            .and_then(|n| n.path.get(1..))
            .filter(|path| matches!(path.len(), 2 | 3))
            .ok_or_else(|| "a table scan has no qualified name".to_string())?;
        Ok(Some(name))
    }
}

/// A table, or a function over nothing or over the rows below.
fn get(op: &Operator, under: &Below, mut rows: Sources) -> Result<Lineage, String> {
    let Some(table) = op.scan()? else {
        let mut of = op.parameters.over(under)?;
        of.extend(union(under.columns));
        let count = match op.column_indexes.len() {
            0 => op.names.len(),
            n => n,
        };
        let mut columns = kept(vec![of; count], &op.projection_ids)?;
        if !op.projected_input.is_empty() {
            columns.extend(kept(under.columns.to_vec(), &op.projected_input)?);
        }
        return Ok(Lineage { columns, rows });
    };
    rows.insert(Source {
        needs: table.to_vec(),
        in_column: None,
    });
    let column = |i: &Index| {
        let at = usize::try_from(i.index).ok();
        let name = match (at.and_then(|at| op.names.get(at)), i.index) {
            (Some(name), _) => name.as_str(),
            // what DuckLake gives each row beside its columns, by the numbers the engine has for them
            (None, u64::MAX) => "rowid",
            (None, 10_000_000_000_000_000_000) => "snapshot_id",
            (None, 0x8000_0000_0000_0000) => "filename",
            _ => return Err(format!("unknown scan column index {}", i.index)),
        };
        Ok(Sources::from([Source {
            needs: table.to_vec(),
            in_column: Some(name.to_string()),
        }]))
    };
    Ok(Lineage {
        columns: kept(
            op.column_indexes
                .iter()
                .map(column)
                .collect::<Result<_, _>>()?,
            &op.projection_ids,
        )?,
        rows,
    })
}

fn join(op: &Operator, left: Lineage, right: Lineage) -> Result<Lineage, String> {
    let both = [left.columns.clone(), right.columns.clone()].concat();
    let side = |columns| Below {
        columns,
        number: None,
    };
    let mut on = op.condition.over(&side(&both))?;
    on.extend(op.predicate.over(&side(&both))?);
    for c in &op.conditions {
        match &c.right {
            Some(of_right) => {
                on.extend(c.left.over(&side(&left.columns))?);
                on.extend(of_right.over(&side(&right.columns))?);
            }
            None => on.extend(c.left.over(&side(&both))?),
        }
    }
    let mut given = kept(left.columns, &op.left_projection_map)?;
    let others = kept(right.columns, &op.right_projection_map)?;
    let decided = union([&left.rows, &right.rows, &on]);
    let met = union([&right.rows, &on]);
    let rows = match op.join_type.as_str() {
        "SEMI" | "ANTI" => decided,
        "RIGHT_SEMI" | "RIGHT_ANTI" => {
            given = others;
            decided
        }
        // whether a row of the right side met the left one's: a value, and no row more or less
        "MARK" => {
            given.push(met);
            left.rows
        }
        // the one row of a subquery beside each row of the left side
        "SINGLE" => {
            given.extend(others.iter().map(|c| union([c, &met])));
            left.rows
        }
        "INNER" | "LEFT" | "RIGHT" | "FULL" | "OUTER" => {
            given.extend(others);
            decided
        }
        other => {
            return Err(format!(
                "the plan contains a join type that the server does not support: {other}"
            ));
        }
    };
    Ok(Lineage {
        columns: given,
        rows,
    })
}

/// Rows under one another. Where equal rows are one, or are taken away, every column decides them.
fn set_operation(of: &[Lineage], all: bool) -> Result<Lineage, String> {
    let width = of.first().map_or(0, |b| b.columns.len());
    if of.iter().any(|b| b.columns.len() != width) {
        return Err("a set operation whose inputs have different numbers of columns".into());
    }
    let columns: Vec<Sources> = (0..width)
        .map(|i| union(of.iter().filter_map(|b| b.columns.get(i))))
        .collect();
    let mut rows = union(of.iter().map(|b| &b.rows));
    if !all {
        rows.extend(union(&columns));
    }
    Ok(Lineage { columns, rows })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_can_follow_its_fields() {
        for (class, fields) in [
            ("BOUND_REF", r#""index":3"#),
            (
                "BOUND_COLUMN_REF",
                r#""binding":{"table_index":4,"column_index":2}"#,
            ),
            (
                "BOUND_FUNCTION",
                r#""children":[{"index":3,"expression_class":"BOUND_REF"}]"#,
            ),
            (
                "BOUND_LAMBDA",
                r#""captures":[{"index":2,"expression_class":"BOUND_REF"}],"children":[{"index":3,"expression_class":"BOUND_REF"}]"#,
            ),
        ] {
            let a: References =
                serde_json::from_str(&format!(r#"{{"expression_class":"{class}",{fields}}}"#))
                    .unwrap();
            let b: References =
                serde_json::from_str(&format!(r#"{{{fields},"expression_class":"{class}"}}"#))
                    .unwrap();
            assert_eq!(a, b);
            assert_eq!(a.own.len(), 1);
        }
    }

    #[test]
    fn incomplete_lineage_still_has_scan_dependencies() {
        let scan = r#"{"type":"LOGICAL_GET","qname":{"path":["seq_scan"]},"function_data":{"qualified_name":{"path":["lake","s","t"]}},"column_indexes":[{"index":123456}]}"#;
        for plan in [
            scan.to_string(),
            format!(r#"{{"type":"NEW","children":[{scan}]}}"#),
        ] {
            let mut scans = BTreeSet::new();
            let result = read(
                &format!(r#"{{"error":false,"plans":[{plan}]}}"#),
                1,
                &mut scans,
            );
            assert!(result.is_err());
            assert!(scans.contains(&vec!["s".into(), "t".into()]));
        }
    }
}
