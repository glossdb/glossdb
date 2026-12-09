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

`gloss.reads` gives, for a view, every table and view it reads, through
every view between. The facts stated on those are what shapes the
output beside its own query.

```sql read
SELECT in_schema, in_part, in_object FROM gloss.reads WHERE (schema_name, part, object_name) = ('<contract>', '', '<output>');
SELECT sql FROM duckdb_views() WHERE schema_name = '<contract>' AND view_name = '<output>';
```

Column by column, `gloss.lineage` follows the output back to the tables:
the table columns each output column's value is made from, and apart from
those the table columns that decide which rows the output has (joins,
filters, groups, of the output and of every view it reads). From the
table on, the load says the file. `gloss.dependent` is the same from the
other end: what rests on one column of a table. A row with `basis`
`not read` names a view on the way the server could not read; the
lineage is not whole there, say so.

```sql read
SELECT column_name, basis, in_schema, in_object, in_column, hops FROM gloss.lineage('<contract>', '<output>');
SELECT schema_name, part, object_name, column_name, basis FROM gloss.dependent('<source>', '<table>', '<column>');
```

What a view does with a column is in its query: read it. A number or a
condition written there and stated nowhere is a rule nobody stated; say
so.

## The questions an auditor asks, and where the answer is

| Question | Read |
|---|---|
| Which facts are stated on this output and on what it reads? | `gloss.fact('<schema>')`, for the output's contract and for the schema of each row of `gloss.reads` |
| Who stated each, why, since when? | `author`, `reason`, `snapshot_id` of `gloss.fact('<schema>')`; the time is the snapshot's in `lake.snapshots()` |
| What does each term of the contract rest on? | `basis` of `gloss.fact('<contract>')`: `decided`, `measured` or `assumed` |
| Which did a person decide? | `decision` of `gloss.fact('<contract>')`, then `<contract>._gloss.decision` and its question |
| What do the checks find, and how much does each matter? | `gloss.check_state`: `severity`, and `sql`, the query that counts its rows now |
| Which rows break a stated filter? | the row view `<schema>._checks.<table>_checked` |
| What waits for a person? | `gloss.question_open('<schema>')`, for each source and contract |
| How does a contract stand? | `gloss.contract_state('<contract>')`; the document is `gloss.odcs('<contract>')` |
| Which source columns does this figure come from? | `gloss.lineage('<contract>', '<output>')`, the rows of the column with `basis` `value` |
| What rests on this column, or on a fact assumed about it? | `gloss.dependent('<source>', '<table>', '<column>')`: by value, or by deciding rows |
| Is a view built on a column that is gone? | `gloss.column_gone` |
| Is a stated fact not understood? | `problem` of `gloss.fact('<schema>')` |
| What is each table and column: a fact or a dimension, a measure, how it adds up, what empty means? | `role`, `fact_type`, `additivity`, `unit`, `empty_means` in `gloss.fact('<schema>')`; what nobody stated is in `gloss.not_stated` |
| How does the contract hold, by dimension of quality? | `dimension` of `gloss.check_state`, with each check's `sql` |
| Who changed what, and why? | `lake.snapshots()`: author, message, what changed |
| How was it at an earlier time? | `FROM <schema>.<name> AT (VERSION => <snapshot_id>)` for a table, an output, a check or a row view |

```sql read
SELECT object_name, column_name, property, value, author, reason, decision, basis FROM gloss.fact('<contract>') WHERE part = '';
SELECT snapshot_id, snapshot_time, author, commit_message FROM lake.snapshots() ORDER BY snapshot_id DESC LIMIT 20;
```

## How to answer

- One statement per fact, finding or open question, each with its
  value, who, why, since when, and the read you took it from.
- Tell apart what an agent assumed from what a person decided.
- Say what the lake does not hold. An answer taken from a query's text
  or from the data is weaker than one from a stated fact: mark it.
