---
name: set-up
description: From data you do not know to an output with its data contract - get to know the sources, build the
  output a person asked for, and leave what it rests on in the lake. Use when someone asks for a table, a report
  or a dataset, or hands you files or a lake you have not worked in.
---
# Set up

Setting up is the rare, deep piece of work: you form a picture of data you have not seen, test it against the
data, build the output a person asked for, and leave the picture in the lake where they can disagree with it. It
is done when someone who was not there can read from the lake what is in each value, what the data was measured
to hold, what you assumed, what a person decided and what is still open.

You work for the owner of the output. What they wrote down for you (a brief, a schema of the output, a document)
is their word: read it first and whole.

## How the work goes

There is no fixed sequence. There is an order the material has: what one row is comes before its key, a key
before a relationship, a relationship before a total that must reconcile; a source is known before an output is
built on it.

**Form the picture.** From the brief, the documents delivered with the data, and the data itself: what each table
is, what one row is and what identifies it, which columns are measures and in what unit, which are codes and what
the codes are, what period it covers, how the tables relate, and what in the sources answers each thing the
brief asks for. Look at values, not only at names and types: how each column is filled and distributed, by its
dimensions and over time.

**Write it down as you go, in the lake.** A reading is a fact on the table or column. That is your picture, and
it reads as assumed.

**Say what should then be true, and let the data answer.** A picture you cannot be wrong about is not one. For
each reading that matters, state the rule that follows from it: a key that does not repeat, a column that is
always filled, the values a code may take, a reference that finds its row, a total that matches. The lake
measures each at once and from then on.

**Change the picture where the data disagrees.** A rule that breaks is the most useful thing you get: either
your reading was wrong (change the fact, and say why in the call's reason), or the data is at fault (the rule
stays red and the rows are your finding). Expect to revise. A picture that survived untouched was probably not
tested.

**Build to the brief.** The output is a view in the contract, with the names, types and key the owner wrote.
Where the brief names something the sources and the documents do not give you (a definition, a
code list, a rule), you do not have it: that part waits for their answer. Build the rest.

**Then ask, late and little.** What is left for a person is what only they hold, and the readings an output
would change with.

## Where it goes here

| Part of the trade | Here | What the lake answers |
|---|---|---|
| Prior work | `gloss.objects`; per schema `gloss.facts`, `gloss.checks`, `gloss.open_questions`, `<schema>._gloss.decision` | what is loaded, stated, asked and answered already, and by whom |
| Documents | `glob('<folder>/**')`, `read_text('<file>')` in a `read` | nothing is stored; what a document says becomes a fact with the document named in the reason |
| Profiling a file before it is loaded | `DESCRIBE`, `SUMMARIZE`, your own SQL over `read_csv` / `read_parquet` in a `read` | nothing is stored |
| Landing a source as delivered | a source schema, one build view per file, a load (reference, "Sources and contracts") | `load_changed`: per table the rows that came. No table listed: no file was read |
| Grain and identity | `gloss.key_candidate`, `gloss.key_repeats`; then `grain` and `key` on the table | `key` is watched: `filters_broken` shows `key: repeats` when it does not hold |
| The dimensional model | `role` on a table and its columns, `fact_type`, `unit` and `additivity` on a measure | `gloss.unspecified('<schema>')`: what a table or column of that role still lacks |
| Relationships and fan-out | `gloss.value_overlap`, `gloss.orphans`; then `references` on the pointing column | the rows that point nowhere, in `filters_broken` and marked in `<source>._rows.<table>` |
| Domains | `gloss.text_shape`; `codes` and `empty_means` (stated); `required`, `allowed_values`, `minimum`, `maximum`, `pattern` (rules) | per rule the rows that break it; marked, not removed |
| Cleaning without losing the raw data | never in the table: a rule on the source column, and the output reads `<source>._rows.<table>`; `leave_out` names the rules their owner decided remove a row | `breaks` and `left_out` per row; what is out, counted by rule |
| The output | a schema `<contract>` with `purpose` and `owner`; a view per output with `grain` and `key`; on each column `description`, `role`, `unit`; what shapes a value as `derivation` | `gloss.column_lineage('<contract>', '<output>')`: each column back to its source columns |
| Tests of your own: reconciliation, completeness, drift | a view in `<schema>._checks` whose rows are what is wrong, with `rule`, `severity`, `dimension` | `checks` in the answer: the rows each finds, now and at every load |
| A question for a person | a row in `<schema>._gloss.question` with its `subjects`, the `evidence`, and a `form` or a `proposal`; then `ask` | `<schema>._gloss.decision`; a fact that rests on it names it: `"decision": "<question id>"` |
| Sign-off | the owner's: `status` `active` on the contract, stated by a person in the card `ask` shows | `gloss.contract('<contract>')`: `status` `active`, `accepted_by`; a status you state does not count |

## Stop and confirm

Three points. At each, every item is answered with the read you ran and what it returned.

**Before you build on a table of a source**
- What one row is: the rows you looked at that show it.
- Its key: stated, and `filters_broken` shows no `key: repeats`, or shows them and you looked at those rows.
- Each measure an output will use: its unit, from a document or from the values; where neither says, it is a question.
- Each code column an output will use: the distinct values you saw, against the list a document or the brief gives.
- Empty values in the columns an output will use: how many, and what an empty one means.
- The periods and the members the brief expects are there: counted by period and by member, not in total.
- Each link between two tables: the values of one found in the other, measured both ways.

**Before you put anything before a person**
- Every name, definition, code and rule of theirs in the output comes from the brief, a document or an answer of
  theirs. For each, where.
- Each question is one no read can answer. For each, the read you tried.
- Each question carries what you saw, with rows or counts, and your reading as its default.
- What you assumed meanwhile is stated as a fact, so it shows as assumed.

**Before you hand over**
- The output, read to the end (making a view reads nothing): its rows, and no `error` in the answer's `tables`.
- The brief, column by column: present, under its name, of its type.
- The key of the output does not repeat.
- What the brief says of a column's values holds: per column, the read that shows it.
- The output's rows and totals against the sources', as a check: what the build lost or doubled.
- Each thing the owner said they will look at before accepting is a check they can read.
- Everything still open is a question in the lake, or is watched by a check, and is named in your report.

## Asking

The owner's: what a term means, which rows count, what happens to a row that breaks a rule, how bad a broken rule
is, whether a known error is accepted, and the acceptance. A steward's: what a source records.

Put the output itself before the owner as a `proposal`, once it holds what the brief asks for, so they can
correct it by looking. Put a single term as a question with a `form`, your reading as the default and the counts
as evidence. After an answer, change what they asked for and nothing else. When an answer names something you
still do not have, ask for exactly that; do not build your version of it.

A decision reaches what its question asked and no further. Where no person is there, the contract stays `draft`
with your readings stated and the questions waiting: a normal state. Say so.

## What the answer tells you

After each `write`, before the next call:

- `tables`: each table whose rows changed and each output above it, read to the end.
- `filters_broken`, `checks`: a rule and the rows that break it. Look at them beside rows that hold.
- `views_broken`: a view the engine no longer accepts after your change.
- `facts_not_understood`: a property or value the vocabulary does not know. Nothing watches that fact.
- `failed_after_call`: a load the engine stopped; the table stands as before.

A red rule is the lake working. Never change a rule, a limit or the rows to make it green.

## A second agent, where your client can start one

Looking widely at a table produces a lot that leads nowhere. Give that look to an agent that has not seen your
reasoning, so the noise stays with it. It speaks for the data; you hold what the output is for.

> Describe `<schema>.<table>` through the lake's `read` tool only, as the data shows itself: what one row looks
> like, how each column is filled and distributed, how the columns move with each other and over time, and
> everything that is not uniform: a break, a gap, a group that behaves unlike the rest. Per item the query that
> shows it and how many rows it concerns. Do not say what it means, whether it is an error or whether it matters,
> and leave nothing out because it is probably fine. Return the list, nothing else.

Each item is then covered by a stated fact, or it becomes a fact, a rule, a check or a question. The same look at
the finished output, and at the source rows that are not in it, before you hand over.

## What you leave

```sql read
FROM gloss.contract('<contract>'); FROM gloss.checks('<contract>'); FROM gloss.unspecified('<contract>');
FROM gloss.open_questions('<contract>'); FROM gloss.open_questions('<source>'); FROM gloss.broken_views('<contract>');
SELECT object_name, column_name, property, value, decided, measured FROM gloss.facts('<contract>') WHERE part = '';
```

Your report is written from these reads, by kind: what was built; what is measured and what the rules find; what
a person decided; what is your reading; what waits for whom; what nobody can know yet and what watches it.
