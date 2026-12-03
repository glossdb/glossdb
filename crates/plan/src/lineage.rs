//! Lineage: for each column a query returns, what flows into its value,
//! and for the query as a whole what decides which rows there are.

use crate::Unread;
use crate::bound::{Expression, Join, Name, Op, Operator, Scan};
use std::collections::{BTreeMap, BTreeSet};

/// Where a value comes from.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// A column of a lake table; no column name for one the lake adds to
    /// every row (its identifier, the snapshot that wrote it).
    Column { table: Name, column: Option<String> },
    /// A stated fact; a part is none where the plan compares it with no
    /// constant, so which fact is read depends on the data.
    Fact {
        subject: Option<String>,
        key: Option<String>,
    },
    /// A table function that is no scan of a lake table.
    Function(String),
}

/// The table that holds the stated facts, and its two columns a read
/// names a fact by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactTable {
    pub table: Name,
    pub subject: String,
    pub key: String,
}

/// One column of a result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    /// The type as the plan names it; empty where it gives none.
    pub kind: String,
    /// What flows into the value.
    pub value: BTreeSet<Source>,
}

/// What a query returns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lineage {
    pub columns: Vec<Column>,
    /// What decides which rows there are: filters, joins, groups.
    pub rows: BTreeSet<Source>,
}

struct Walk<'a> {
    facts: &'a FactTable,
    ctes: BTreeMap<u64, Lineage>,
}

fn sources(e: &Expression, input: &Lineage, out: &mut BTreeSet<Source>) -> Result<(), Unread> {
    match e {
        Expression::Constant(_) => Ok(()),
        Expression::Bound { .. } => Err(Unread::Expression(
            "a column of an operator that is not the input".into(),
        )),
        Expression::Column { index, kind } => {
            let column = input.columns.get(*index).ok_or_else(|| {
                Unread::Layout(format!(
                    "a reference to column {index} of {}",
                    input.columns.len()
                ))
            })?;
            if !kind.is_empty() && !column.kind.is_empty() && *kind != column.kind {
                return Err(Unread::Layout(format!(
                    "a {kind} reference lands on a {} column",
                    column.kind
                )));
            }
            out.extend(column.value.iter().cloned());
            Ok(())
        }
        Expression::Call { inputs, .. } => inputs.iter().try_for_each(|i| sources(i, input, out)),
        Expression::Lambda { captures, .. } => {
            captures.iter().try_for_each(|c| sources(c, input, out))
        }
    }
}

fn all(es: &[Expression], input: &Lineage, out: &mut BTreeSet<Source>) -> Result<(), Unread> {
    es.iter().try_for_each(|e| sources(e, input, out))
}

fn column(e: &Expression, input: &Lineage) -> Result<Column, Unread> {
    let mut value = BTreeSet::new();
    sources(e, input, &mut value)?;
    Ok(Column {
        kind: e.kind().to_string(),
        value,
    })
}

fn kept(columns: Vec<Column>, positions: &[usize]) -> Result<Vec<Column>, Unread> {
    if positions.is_empty() {
        return Ok(columns);
    }
    positions
        .iter()
        .map(|&i| {
            columns
                .get(i)
                .cloned()
                .ok_or_else(|| Unread::Layout("a column kept past the input".into()))
        })
        .collect()
}

/// A constant's text, through the casts the binder wraps it in.
fn constant(e: &Expression) -> Option<&str> {
    match e {
        Expression::Constant(text) => text.as_deref(),
        Expression::Call {
            op: Op::Cast,
            inputs,
            ..
        } => match inputs.as_slice() {
            [inner] => constant(inner),
            _ => None,
        },
        _ => None,
    }
}

/// What decides a match of a join on conditions that each compare the
/// two sides: the right side's rows, and what the conditions read.
fn matched_on(
    left: &Lineage,
    right: &Lineage,
    on: &[(Expression, Expression)],
) -> Result<BTreeSet<Source>, Unread> {
    let mut matched = right.rows.clone();
    for (l, r) in on {
        sources(l, left, &mut matched)?;
        sources(r, right, &mut matched)?;
    }
    Ok(matched)
}

/// The same for a join on one condition over both sides: it numbers the
/// left side's columns, then the right side's.
fn matched_by(
    left: &Lineage,
    right: &Lineage,
    condition: &Expression,
) -> Result<BTreeSet<Source>, Unread> {
    let both = Lineage {
        columns: left.columns.iter().chain(&right.columns).cloned().collect(),
        rows: BTreeSet::new(),
    };
    let mut matched = right.rows.clone();
    sources(condition, &both, &mut matched)?;
    Ok(matched)
}

fn joined(
    left: Lineage,
    right: Lineage,
    join: Join,
    matched: BTreeSet<Source>,
    left_kept: &[usize],
    right_kept: &[usize],
) -> Result<Lineage, Unread> {
    let mut columns = kept(left.columns, left_kept)?;
    let mut rows = left.rows;
    match join {
        Join::Both => {
            columns.extend(kept(right.columns, right_kept)?);
            rows.extend(matched);
        }
        Join::Left => rows.extend(matched),
        // the left side's rows all stay; the match is a value
        // the left side's rows all stay; which row of the right side a
        // row gets is part of each value it takes from there
        Join::Single => {
            for mut c in kept(right.columns, right_kept)? {
                c.value.extend(matched.iter().cloned());
                columns.push(c);
            }
        }
        Join::Mark => columns.push(Column {
            kind: "BOOLEAN".into(),
            value: matched,
        }),
    }
    Ok(Lineage { columns, rows })
}

/// A table function over the rows of `input`: its columns take from
/// what it is given, the input's columns it does not pass on.
fn through(input: Lineage, function: &Scan, passed: &[usize]) -> Result<Lineage, Unread> {
    let mut given = BTreeSet::new();
    for (i, column) in input.columns.iter().enumerate() {
        if !passed.contains(&i) {
            given.extend(column.value.iter().cloned());
        }
    }
    if function.function != "unnest" {
        given.insert(Source::Function(function.function.clone()));
    }
    let mut columns: Vec<Column> = function
        .columns
        .iter()
        .map(|(_, kind)| Column {
            kind: kind.clone(),
            value: given.clone(),
        })
        .collect();
    for &i in passed {
        columns.push(
            input
                .columns
                .get(i)
                .cloned()
                .ok_or_else(|| Unread::Layout("a column passed on past the input".into()))?,
        );
    }
    // how many rows come out depends on what it is given
    let mut rows = input.rows;
    rows.extend(given);
    Ok(Lineage { columns, rows })
}

/// Columns of these types that take from nothing.
fn unsourced(kinds: &[String]) -> Vec<Column> {
    kinds
        .iter()
        .map(|kind| Column {
            kind: kind.clone(),
            value: BTreeSet::new(),
        })
        .collect()
}

/// The rows of a `VALUES` list: a column takes from what any row's
/// expression for it reads.
fn values(input: Lineage, rows: &[Vec<Expression>], kinds: &[String]) -> Result<Lineage, Unread> {
    let mut columns = unsourced(kinds);
    for row in rows {
        if row.len() != columns.len() {
            return Err(Unread::Layout("a row of values of another width".into()));
        }
        for (column, e) in columns.iter_mut().zip(row) {
            sources(e, &input, &mut column.value)?;
        }
    }
    Ok(Lineage {
        columns,
        rows: input.rows,
    })
}

fn united(branches: Vec<Lineage>) -> Result<Lineage, Unread> {
    let mut branches = branches.into_iter();
    let mut out = branches
        .next()
        .ok_or_else(|| Unread::Layout("a union without inputs".into()))?;
    for branch in branches {
        if branch.columns.len() != out.columns.len() {
            return Err(Unread::Layout("a union of unequal widths".into()));
        }
        for (o, b) in out.columns.iter_mut().zip(branch.columns) {
            o.value.extend(b.value);
        }
        out.rows.extend(branch.rows);
    }
    Ok(out)
}

impl Walk<'_> {
    fn scans_facts(&self, scan: &Scan) -> bool {
        scan.table.as_ref() == Some(&self.facts.table)
    }

    fn is_fact_row(&self, source: &Source) -> bool {
        matches!(source, Source::Column { table, .. } if *table == self.facts.table)
    }

    fn renamed(&self, set: &BTreeSet<Source>, fact: &Source) -> BTreeSet<Source> {
        set.iter()
            .map(|s| {
                if self.is_fact_row(s) {
                    fact.clone()
                } else {
                    s.clone()
                }
            })
            .collect()
    }

    /// The fact a filter right on the fact table reads: what it compares
    /// the subject and the key with.
    fn fact_read(&self, scan: &Scan, predicates: &[Expression]) -> Source {
        let (mut subject, mut key) = (None, None);
        for predicate in predicates {
            let Expression::Call {
                op: Op::Equal,
                inputs,
                ..
            } = predicate
            else {
                continue;
            };
            let [left, right] = inputs.as_slice() else {
                continue;
            };
            for (a, b) in [(left, right), (right, left)] {
                let Expression::Column { index, .. } = a else {
                    continue;
                };
                let Some((Some(name), _)) = scan.columns.get(*index) else {
                    continue;
                };
                let Some(text) = constant(b) else { continue };
                if *name == self.facts.subject {
                    subject = Some(text.to_string());
                } else if *name == self.facts.key {
                    key = Some(text.to_string());
                }
            }
        }
        Source::Fact { subject, key }
    }

    fn filter(
        &mut self,
        input: &Operator,
        predicates: &[Expression],
        positions: &[usize],
    ) -> Result<Lineage, Unread> {
        let read = self.of(input)?;
        let mut rows = read.rows.clone();
        all(predicates, &read, &mut rows)?;
        let mut out = Lineage {
            columns: kept(read.columns, positions)?,
            rows,
        };
        if let Operator::Scan(scan) = input
            && self.scans_facts(scan)
        {
            let fact = self.fact_read(scan, predicates);
            out.rows = self.renamed(&out.rows, &fact);
            for c in &mut out.columns {
                c.value = self.renamed(&c.value, &fact);
            }
        }
        Ok(out)
    }

    fn aggregate(
        &mut self,
        input: &Operator,
        groups: &[Expression],
        aggregates: &[Expression],
    ) -> Result<Lineage, Unread> {
        let input = self.of(input)?;
        let mut columns: Vec<Column> = groups
            .iter()
            .map(|e| column(e, &input))
            .collect::<Result<_, _>>()?;
        // which rows are put together decides an aggregate's value
        let mut together = input.rows.clone();
        for group in &columns {
            together.extend(group.value.iter().cloned());
        }
        for e in aggregates {
            let mut c = column(e, &input)?;
            c.value.extend(together.iter().cloned());
            columns.push(c);
        }
        // without groups there is one row, whatever the input
        let rows = if groups.is_empty() {
            BTreeSet::new()
        } else {
            together
        };
        Ok(Lineage { columns, rows })
    }

    /// A recursive expression: what a step reads of it is what the rows
    /// before that step hold, so the steps are walked until one adds
    /// nothing.
    fn recursive(
        &mut self,
        index: u64,
        start: &Operator,
        step: &Operator,
    ) -> Result<Lineage, Unread> {
        let start = self.of(start)?;
        let mut held = start.clone();
        loop {
            self.ctes.insert(index, held.clone());
            let next = united(vec![start.clone(), self.of(step)?])?;
            if next == held {
                return Ok(held);
            }
            held = next;
        }
    }

    /// A join of two sides, on conditions that each compare the two or
    /// on one condition over both.
    fn join(&mut self, operator: &Operator) -> Result<Lineage, Unread> {
        let (Operator::Join {
            left,
            right,
            join,
            left_kept,
            right_kept,
            ..
        }
        | Operator::JoinOn {
            left,
            right,
            join,
            left_kept,
            right_kept,
            ..
        }) = operator
        else {
            return Err(Unread::Layout("a join that is none".into()));
        };
        let (left, right) = (self.of(left)?, self.of(right)?);
        let matched = match operator {
            Operator::JoinOn { condition, .. } => matched_by(&left, &right, condition)?,
            Operator::Join { on, .. } => matched_on(&left, &right, on)?,
            _ => BTreeSet::new(),
        };
        joined(left, right, *join, matched, left_kept, right_kept)
    }

    fn of(&mut self, operator: &Operator) -> Result<Lineage, Unread> {
        match operator {
            Operator::Scan(scan) => Ok(Lineage {
                columns: scan
                    .columns
                    .iter()
                    .map(|(name, kind)| Column {
                        kind: kind.clone(),
                        value: BTreeSet::from([match &scan.table {
                            Some(table) => Source::Column {
                                table: table.clone(),
                                column: name.clone(),
                            },
                            None => Source::Function(scan.function.clone()),
                        }]),
                    })
                    .collect(),
                rows: BTreeSet::new(),
            }),
            Operator::Through {
                input,
                function,
                passed,
            } => through(self.of(input)?, function, passed),
            Operator::Dummy => Ok(Lineage {
                columns: vec![Column {
                    kind: String::new(),
                    value: BTreeSet::new(),
                }],
                rows: BTreeSet::new(),
            }),
            Operator::Held { kinds } => Ok(Lineage {
                columns: unsourced(kinds),
                rows: BTreeSet::new(),
            }),
            Operator::Values { input, rows, kinds } => {
                let input = self.of(input)?;
                values(input, rows, kinds)
            }
            Operator::Projection { input, columns } => {
                let input = self.of(input)?;
                Ok(Lineage {
                    columns: columns
                        .iter()
                        .map(|e| column(e, &input))
                        .collect::<Result<_, _>>()?,
                    rows: input.rows,
                })
            }
            Operator::Filter {
                input,
                predicates,
                kept,
            } => self.filter(input, predicates, kept),
            Operator::Limit { input } => self.of(input),
            Operator::Order {
                input,
                by,
                kept: positions,
            } => {
                let input = self.of(input)?;
                // under a limit, the order decides which rows are left
                let mut rows = input.rows.clone();
                all(by, &input, &mut rows)?;
                Ok(Lineage {
                    columns: kept(input.columns, positions)?,
                    rows,
                })
            }
            Operator::Distinct { input, on } => {
                let input = self.of(input)?;
                let mut rows = input.rows.clone();
                all(on, &input, &mut rows)?;
                Ok(Lineage {
                    columns: input.columns,
                    rows,
                })
            }
            Operator::Aggregate {
                input,
                groups,
                aggregates,
            } => self.aggregate(input, groups, aggregates),
            Operator::Cross { left, right } => {
                let (mut left, right) = (self.of(left)?, self.of(right)?);
                left.columns.extend(right.columns);
                left.rows.extend(right.rows);
                Ok(left)
            }
            Operator::Join { .. } | Operator::JoinOn { .. } => self.join(operator),
            Operator::Union { inputs } => {
                let branches = inputs
                    .iter()
                    .map(|i| self.of(i))
                    .collect::<Result<Vec<_>, _>>()?;
                united(branches)
            }
            Operator::Unnest { input, lists } => {
                let mut input = self.of(input)?;
                let unnested: Vec<Column> = lists
                    .iter()
                    .map(|e| column(e, &input))
                    .collect::<Result<_, _>>()?;
                // how many rows come out depends on the lists
                for u in &unnested {
                    input.rows.extend(u.value.iter().cloned());
                }
                input.columns.extend(unnested);
                Ok(input)
            }
            Operator::Window { input, functions } => {
                let mut input = self.of(input)?;
                // a window function looks at other rows of its input
                let windows: Vec<Column> = functions
                    .iter()
                    .map(|e| {
                        let mut c = column(e, &input)?;
                        c.value.extend(input.rows.iter().cloned());
                        Ok(c)
                    })
                    .collect::<Result<_, Unread>>()?;
                input.columns.extend(windows);
                Ok(input)
            }
            Operator::Cte {
                index,
                definition,
                query,
            } => {
                let defined = self.of(definition)?;
                self.ctes.insert(*index, defined);
                self.of(query)
            }
            Operator::Recursive { index, start, step } => self.recursive(*index, start, step),
            Operator::CteRef { index, width } => {
                let cte = self.ctes.get(index).cloned().ok_or_else(|| {
                    Unread::Layout(format!("a reference to CTE {index}, not defined above it"))
                })?;
                if cte.columns.len() != *width {
                    return Err(Unread::Layout("a CTE referred to at another width".into()));
                }
                Ok(cte)
            }
        }
    }
}

/// The lineage of the rows an operator returns. A read of the fact table
/// that names no fact stays in as a fact with no subject and no key.
pub fn lineage(rows: &Operator, facts: &FactTable) -> Result<Lineage, Unread> {
    let mut walk = Walk {
        facts,
        ctes: BTreeMap::new(),
    };
    let mut out = walk.of(rows)?;
    let any = Source::Fact {
        subject: None,
        key: None,
    };
    out.rows = walk.renamed(&out.rows, &any);
    for c in &mut out.columns {
        c.value = walk.renamed(&c.value, &any);
    }
    Ok(out)
}
