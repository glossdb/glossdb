---
name: audit
description: Answer from the lake alone how an output's values came about - which facts are stated on it, who stated each and why, what a person decided, what the checks find, what is open, how it was at an earlier time. Use for questions of an auditor or an owner about an existing output.
---

# Audit

Change nothing: use `read` calls only. Answer from what the lake holds,
and say for every statement where you took it from.

## Who you work with

**A reader** who wants to know whether to rely on an output, or **an auditor** who asks
how a value came about. They decide what is good enough for their use. You give them
the record, and say where it ends.

## Start from what the output reads

`gloss.upstream` gives, for a view, every table and view it reads, through
every view between. The facts stated on those are what shapes the
output beside its own query.

```sql read
SELECT schema_name, part, object_name, kind, distance FROM gloss.upstream('<contract>', '<output>');
SELECT sql FROM duckdb_views() WHERE schema_name = '<contract>' AND view_name = '<output>';
```

### Where a figure comes from: `gloss.column_lineage`

The question: which columns of which source tables is this output column made from,
and which columns decide whether a row is in the output at all?

```sql read
SELECT column_name, basis, in_schema, in_object, in_column, distance
FROM gloss.column_lineage('<contract>', '<output>') WHERE basis <> 'not read' ORDER BY column_name, basis, distance;
```

One row is one place an output column ends at: a column of a table, or a view that makes the value itself:

- `basis` `value`: the column is in the expression that makes the output column,
  through every view between. That is wider than "is copied": a column a `CASE`
  tests is listed beside the one it returns. Several rows for one output column mean
  an expression over several columns, or the same figure taken from several systems.
  The lineage says which columns to look at; what is done with them is in the view's
  query (`duckdb_views()`, `sql`).
- `basis` `rows`, with `column_name` empty: the column is in no output value, and
  decides which rows the output has: a join, a filter or a group, of the output or of
  a view it reads. A wrong value there loses or doubles rows, and no figure looks wrong.
- `in_object` a view and `in_column` empty: constants written into that view (rates,
  a code mapping). A source like any other, without a table: read it in the view's
  query, and ask who keeps it current.
- `distance`: 1 for a table the output names itself, one more for each view between; the same count as in `gloss.upstream`.

For one figure, name the column: `WHERE column_name = '<column>'`. From the table on,
the load says the file.

**Is the lineage whole?** Rows with `basis` `not read` name a view on the way
(`in_object`) and a place in its query that is not followed to a table, in
`in_column`: `filter on f`, `join on d`, the name being the one the query uses there.
It is mostly a join or filter inside one branch of a `UNION` that names its table by
an alias. No such row: every source is listed. Otherwise read that place in the
view's query and add what it names by hand.

```sql read
SELECT DISTINCT in_schema, in_part, in_object, in_column AS place
FROM gloss.column_lineage('<contract>', '<output>') WHERE basis = 'not read';
```

### What rests on a column: `gloss.column_impact`

The same graph from the other end. The question: if this column of a source table is
wrong, changes its meaning or goes, which output columns carry it, which views get
other rows, and which checks watch it?

```sql read
SELECT schema_name, part, object_name, column_name, basis, distance
FROM gloss.column_impact('<source>', '<table>', '<column>') WHERE basis <> 'not read' ORDER BY distance;
```

One row is one view above the table: with `basis` `value` the column of it that is
made from yours; with `basis` `rows` and no column, a view whose rows yours decides,
and with it everything that view feeds. `part` `_checks` are checks, `part` `_rows` row views:
those rows say what watches the column. No row for an output means it does not
depend on the column, as far as the lineage is whole: a row with `basis` `not read`
names, once, a view above the table that has a place not followed to a table. Whether
that view depends on your column is in its query; the row is about the view, and is
the same for every column of the table. The same read answers for a column of a view
of constants: what is made from this rate.

The checks that watch it, and the facts stated on what is made from it:

```sql read
SELECT DISTINCT c.object_name, c.rule, c.severity, i.basis
FROM gloss.checks('<contract>') c JOIN gloss.column_impact('<source>', '<table>', '<column>') i
  ON (i.schema_name, i.part, i.object_name) = (c.schema_name, c.part, c.object_name) WHERE i.basis <> 'not read';
SELECT f.object_name, f.column_name, f.property, f.value, f.decided, f.measured
FROM gloss.facts('<contract>') f JOIN gloss.column_impact('<source>', '<table>', '<column>') i
  ON (i.schema_name, i.part, i.object_name, i.column_name) = (f.schema_name, f.part, f.object_name, f.column_name)
WHERE i.basis = 'value';
```

That a check reads the column does not mean it would notice a change to it. What a
check tests is its view's query; `sql` of `gloss.checks` only counts the rows it finds:

```sql read
SELECT view_name, sql FROM duckdb_views() WHERE schema_name = '_checks' AND view_name = '<check>';
```

A table, view or column the lake does not have is an error that names it. No row
therefore means what it says: nothing above the table carries the column.

What a view does with a column is in its query: read it. A number or a
condition written there and stated nowhere is a rule nobody stated; say
so.

## The questions an auditor asks, and where the answer is

| Question | Read |
|---|---|
| Which facts are stated on this output and on what it reads? | `gloss.facts('<schema>')`, for the output's contract and for the schema of each row of `gloss.upstream('<contract>', '<output>')` |
| Who stated each, why, since when? | `author`, `reason`, `snapshot_id` of `gloss.facts('<schema>')`; the time is the snapshot's in `lake.snapshots()` |
| What does each term of the contract rest on? | `decided` and `measured` of `gloss.facts('<contract>')`; neither is an assumption |
| Which did a person decide? | `decision` of `gloss.facts('<contract>')`, then `<contract>._gloss.decision` and its question |
| What do the checks find, and how much does each matter? | `gloss.checks('<contract>')`: `severity`, and `sql`, the query that counts its rows now |
| Which rows break a stated filter? | the row view `<schema>._rows.<table>` |
| What waits for a person? | `gloss.open_questions('<schema>')`, for each source and contract |
| How does a contract stand? | `gloss.contract('<contract>')`; the document is `gloss.odcs('<contract>')` |
| Which source columns does this figure come from? | `gloss.column_lineage('<contract>', '<output>')`, the rows of the column with `basis` `value` |
| What rests on this column, or on a fact assumed about it? | `gloss.column_impact('<source>', '<table>', '<column>')`: by value, or by deciding rows |
| Is a view built on a column that is gone? | `gloss.broken_views('<contract>')` |
| Is a stated fact not understood? | `problem` of `gloss.facts('<schema>')` |
| What is each table and column: a fact or a dimension, a measure, how it adds up, what empty means? | `role`, `fact_type`, `additivity`, `unit`, `empty_means` in `gloss.facts('<schema>')`; what nobody stated is in `gloss.unspecified('<schema>')` |
| How does the contract hold, by dimension of quality? | `dimension` of `gloss.checks('<contract>')`, with each check's `sql` |
| Who changed what, and why? | `lake.snapshots()`: author, message, what changed |
| How was it at an earlier time? | `FROM <schema>.<name> AT (VERSION => <snapshot_id>)` for a table, an output, a check or a row view |

```sql read
SELECT object_name, column_name, property, value, author, reason, decision, decided, measured FROM gloss.facts('<contract>') WHERE part = '';
SELECT snapshot_id, snapshot_time, author, commit_message FROM lake.snapshots() ORDER BY snapshot_id DESC LIMIT 20;
```

## How to answer

- One statement per fact, finding or open question, each with its
  value, who, why, since when, and the read you took it from.
- Tell apart what an agent assumed from what a person decided.
- Say what the lake does not hold. An answer taken from a query's text
  or from the data is weaker than one from a stated fact: mark it.
