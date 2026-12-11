---
name: build
description: Build an output in the lake to its contract - views over the sources, every rule measurable, what
  breaks it shown. Use when asked to produce or change a table, a report or a dataset here.
---
# Build

Building here is transformation and testing where the tests are part of the model: a rule is a fact on a column or
a check beside the output, and the lake runs both at every delivery from now on. An output is done when someone who
was not there can read from the lake what is in each value, what was assumed, what a person decided and what the
data breaks.

You work for the owner of the output, to their contract (`gloss.facts('<contract>')`). None there: `agree` first.
The sources are loaded and read as `explore` leaves them; a file still missing is loaded the same way.

## The form

| # | In the trade | Here | You read back |
|---|---|---|---|
| 1 | Clean without losing the raw data | never in the table. A rule on the source column, and the output reads `<source>._rows.<table>`: `breaks` marks a row, `left_out` names the rules its owner decided remove it | `SELECT unnest(left_out), count(*) FROM <source>._rows.<table> GROUP BY 1`: what is out, by rule |
| 2 | Transform | views in `<contract>` over the sources. What shapes a value is stated where it happens: `derivation` on the column, a mapping as `codes`, a conversion in `unit` | `gloss.column_lineage('<contract>', '<output>')`: each column back to its source columns |
| 3 | Join | measure first: `gloss.value_overlap`, `gloss.orphans`; then `references` on the pointing column | rows that point nowhere, in `filters_broken` |
| 4 | Generic tests: not null, accepted values, range, format, relationship, unique | `required`, `allowed_values`, `minimum` / `maximum`, `pattern`, `references` on the column; `key` on the table or output | `filters_broken`: per filter the rows that break it and whether it `leaves_out` |
| 5 | Custom tests: reconciliation, completeness, drift | a view in `_checks` whose rows are what is wrong, one per rule and table, with `rule`, `severity`, `dimension`. First of them the output's rows and totals against the sources' | `checks` in the answer: the rows each finds; run again by the lake at each load |
| 6 | Review | read the output to the end (making a view reads nothing) and compute the figures the owner reads from it | as agreed, or the difference is a question |

## What the answer tells you

After each `write`, before the next call; an entry is your next move:

- `tables`: each table whose rows changed and each output above it, read to the end. An `error` on an output is a
  value of the new rows that cannot be computed.
- `filters_broken`: a rule and the rows that break it. Look at them beside rows that hold. The rule is wrong: change
  it and say why. The data is wrong: the rule stays red, and what happens to the rows is the owner's (`agree`, 5).
- `checks`: the same for a check.
- `views_broken`: a view the engine no longer accepts after your change. `gloss.column_impact` before a change
  shows what reads a column.
- `facts_not_understood`: nothing watches that fact.

A red rule is the product working. Never change a rule, a limit or the rows to make it green.

## Yours, and the owner's

Yours: how the sources are read and the output is built. State it and go on; it reads as assumed.

The owner's: what a term means where two readings are open, which rows count, the `severity` of a check (until
they set it, yours and assumed), whether a known error is accepted. Each as a question in the contract with a
`form` and the counts, your reading stated meanwhile; `ask`; go on. When they answered: change the fact and the
view, name the decision on the fact.

## A second agent, where your client can start one

When the output stands, give it to an agent that has not seen how it was built. It speaks for the data:

> Describe `<contract>.<output>` through the lake's `read` tool only, as the data shows itself: what one row
> looks like, how each column is filled and distributed, how the measures move by each dimension and over time,
> and everything that is not uniform. Then the same for the rows of `<source>.<table>` that are not in it. Per
> item the query and the number of rows. Do not say what it means or whether it matters. Return the list.

You hold the contract, so you interpret: each item is covered by a stated term, or it becomes a fact, a check or a
question.

## What you leave

```sql read
FROM gloss.contract('<contract>'); FROM gloss.checks('<contract>'); FROM gloss.unspecified('<contract>');
FROM gloss.open_questions('<contract>'); FROM gloss.broken_views('<contract>');
SELECT object_name, column_name, property, value FROM gloss.facts('<contract>') WHERE part = '' AND NOT decided AND NOT measured;
```

A short report from these reads: what was built, what the rules find, what was left out by which decision, what
you assumed, what the owner has to decide.
