---
name: contract
description: Build an output someone asked for, to its contract - views on the sources, each term stated with
  what it rests on, every rule measurable, the owner's questions asked late. Use when someone asks for a table,
  a report, a dataset or a figure, usually with a specification of it.
---
# Contract

An output is what someone asked for, as views on the sources. Its contract says what is wanted: each view's
grain and key, each column's name, type and meaning, the rules it holds. What the owner hands you is usually a
specification of that shape: a schema, the definition of a figure. Read it first and whole; it is their word.
What it does not say, the sources' contracts and the data tell you, or the owner does.

It is done when someone who was not there can read from the lake what is in each value, what was measured, what
you assumed, what the owner decided and what is still open.

## Two situations, and how to tell

- **The sources have their contracts.** `gloss.contract('<source>')` and `gloss.facts('<source>')` show them.
  Build on what they state.
- **They do not, or not for what this output needs.** Then the source comes first, as far as this output needs
  it, and you move between the two: a first version of the view, what it reads, those columns described on the
  source (`source`), the view corrected. That is the normal case when one output is wanted now.

The one fixed order: a column is described on its source before a term of the output rests on it.

## How the work goes

**Write a first version of each view early**, as soon as you know the tables: rough, from the specification's
columns. Its lineage says which source columns it reads; those are the ones to get to know. A first version is
a question to the data, not the output.

**Get to know what it reads**, on the source and in the source's contract, not in the output: what a source
column records is stated once, where every other output finds it.

**Then build the view properly.** What shapes a value is stated where it happens: a derivation, a mapping, a
conversion. A rule the output must hold is a fact on its column or a check beside it.

**Where the specification names something neither the sources nor a document give you** (a definition, a code
list, a rule), you do not have it: that part waits for the owner's answer. Build the rest.

**Read the result to the end**, and compute what the owner will read from it.

**Then ask, late and little:** what only the owner holds, and the readings the output would change with.

## Where it goes here

| Part of the trade | Here | What the lake answers |
|---|---|---|
| What the sources are | `gloss.contract('<source>')`, `gloss.facts('<source>')`, `gloss.open_questions('<source>')` | what is stated and on what basis; an open question on a source is a term you cannot promise yet |
| The output | a schema `<output>` with `purpose` and `owner`; a view per table asked for, with `grain` and `key`; on each column `description`, `role`, `unit`, `additivity` | `gloss.unspecified('<output>')`: what is not stated yet |
| What the output does not cover | `limitations` on the schema, in words that hold after the next delivery; what can be counted is a rule or a check | the `sql` of `gloss.checks('<output>')`, run, and `filters_broken`: the count as it is now |
| What a view reads | `gloss.column_lineage('<output>', '<view>')` | each column back to its source columns, and the columns that decide its rows |
| Transformation | views over the sources; `derivation` on the column, a mapping as `codes`, a conversion in `unit` | the lineage, as above |
| Cleaning without losing the raw data | never in the table: a rule on the source column, and the view reads `<source>._rows.<table>`; `leave_out` names the rules whose owner decided they remove a row | `breaks` and `left_out` per row; what is out, counted by rule |
| The result by category and over time | `gloss.slices('<output>.<view>', per := <period>, measure := <measure>)`, and the same on the source table it is built from | the view's members and totals beside the source's: what the build moved between categories or periods |
| Joins | measure first: `gloss.value_overlap`, `gloss.orphans`; then `references` on the pointing column | the rows that point nowhere, in `filters_broken` |
| Generic tests | `required`, `allowed_values`, `minimum`, `maximum`, `pattern`, `references` on the column; `key` on the view | `filters_broken`: per rule the rows that break it |
| Tests of your own: reconciliation, completeness | a view in `<output>._checks` whose rows are what is wrong, with `rule`, `severity`, `dimension`; first the view's rows and totals against the sources' | `checks` in the answer: the rows each finds, now and at every load |
| A question for the owner | a row in `<output>._gloss.question`: a view as `proposal`, or a term with a `form`, your reading as its default and the counts as `evidence`; then `ask` | `<output>._gloss.decision`; a fact that rests on it names it: `"decision": "<question id>"` |
| Sign-off | the owner's: `status` `active`, stated by a person in the card `ask` shows | `gloss.contract('<output>')`: `status` `active`, `accepted_by`; a status you state does not count |

## Stop and confirm

Each item is answered with the read you ran and what it returned.

**Before you put anything before the owner**
- Every name, definition, code and rule of theirs in the output comes from their specification, a document or
  an answer of theirs. For each, where.
- Every source column a view reads is described on its source: `FROM gloss.unspecified('<source>') WHERE column_name <> ''` returns no row.
- Each question is one no read can answer. For each, the read you tried.
- Each question carries what you saw, with rows or counts, and your reading as its default.

**Before you hand over**
- Each view, read to the end (making a view reads nothing): its rows, and no `error` in the answer's `tables`.
- The specification, column by column: present, under its name, of its type.
- What the specification says of a column's values holds: per column, the read that shows it.
- The key of each view does not repeat.
- The view by its categories and periods, after your last change to it: `gloss.slices`, beside the same read on
  the source. Each difference is one you intended.
- The view's rows and totals against the sources', as a check: what the build lost or doubled.
- Everything still open is a question in the lake, or is watched by a check, and is named in your report.
- A second reader has looked at the view as it now stands (below), and you went through what it returned item
  by item: each one changed the view, or became a fact, a check or a question, and your report says which. An
  item is not closed because the view passes your checks: it read the data without your intentions, which is
  what you can no longer do. Where your client can start no agent, your report says that nobody but you looked.

## Asking

The owner's: what a term means, which rows count, what happens to a row that breaks a rule, how bad a broken rule
is, whether a known error is accepted, and the acceptance. What a source records is its owner's: that question
goes into the source.

Put a view before the owner as a `proposal` once it holds what the specification asks for, so they correct it by
looking. After an answer, change what they asked for and nothing else.

A decision reaches what its question asked and no further. Where no person is there, the contract stays `draft`
with your readings stated and the questions waiting: a normal state. Say so.

## What the answer tells you

After each `write`, before the next call:

- `tables`: each table whose rows changed and each view above it, read to the end.
- `filters_broken`, `checks`: a rule and the rows that break it. Look at them beside rows that hold.
- `views_broken`: a view the engine no longer accepts after your change.
- `facts_not_understood`: a property or value the vocabulary does not know. Nothing watches that fact.

A red rule is the lake working. Never change a rule, a limit or the rows to make it green.

## The second reader

You built the view, so you see what you meant. Give it to an agent that has not seen how it was built. It
speaks for the data:

> Describe `<output>.<view>` through the lake's `read` tool only, as the data shows itself: what one row
> looks like, how each column is filled and distributed, how the measures move by each dimension and over time,
> and everything that is not uniform (`gloss.slices` gives a table or view by category and period). Then the same for the rows of `<source>.<table>` that are not in it. Per
> item the query and the number of rows. Do not say what it means or whether it matters. Return the list.

You hold the specification, so you interpret: each item is covered by a stated term, or it becomes a fact, a
check or a question.

## What you leave

```sql read
FROM gloss.contract('<output>'); FROM gloss.checks('<output>'); FROM gloss.unspecified('<output>');
FROM gloss.open_questions('<output>'); FROM gloss.open_questions('<source>'); FROM gloss.broken_views('<output>');
SELECT object_name, column_name, property, value, decided, measured FROM gloss.facts('<output>') WHERE part = '';
```

Your report, from these reads, by kind: what was built; what is measured and what the rules find; what the owner
decided; what is your reading; what waits for whom; what nobody can know yet and what watches it.
