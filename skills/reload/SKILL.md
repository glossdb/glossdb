---
name: reload
description: A new delivery of a source has arrived where a contract already stands. Load it, say how the
  contract stands on it, and bring what no longer holds to the person who settles it. Use when new files arrive
  for a source that is already loaded.
---
# Reload

Reloading here is the scheduled run with its tests, except that no rule of ours holds a delivery back: it is loaded
whether or not it passes, and the lake says how the contract stands on it. Only the engine stops a load (a key
twice in a file, a value that does not convert). There is no gate to defend. Your work
is to read that state, find what no rule names yet, and put each thing where it cannot get lost.

You work for the owner of the output, and you lean on the steward of the source. What they stated and decided
before you is the measure for this delivery, not your first impression of the data.

## The form

| # | In the trade | Here | You read back |
|---|---|---|---|
| 1 | Know the expectations before the run | `gloss.contract('<contract>')`, `gloss.checks('<contract>')`, `gloss.facts(...)` for contract and source, `gloss.open_questions(...)` for both | what is promised, what each rule rests on (`decided`, `measured`, else assumed), what is already open |
| 2 | Run the load | `INSERT INTO <source>._gloss.load VALUES ('<a note on this delivery>')` | `load_changed`: per table the rows that came, went and changed, and `rows_rejected`: lines the reader left out (`gloss.rejected('<source>')` lists them). `failed_after_call`: the engine stopped it and the table stands as before |
| 3 | Read the test results | the same answer: `checks`, `filters_broken`, `views_broken`, and each output above a changed table read to the end | what was promised and does not hold on this delivery |
| 4 | Schema drift | a new column in a file is added to the table by the load; `gloss.column_impact('<source>', '<table>', '<column>')` for one that changed | which outputs carry it and whose rows it decides |
| 5 | Data drift: compare the delivery with what stood | the `read` statement in `load_changed` (`gloss.load_change` with its snapshots filled in); each stated measure by its dimensions and period, now and as it stood: `FROM <source>.<table> AT (VERSION => <snapshot_id>)`, with the `snapshot_id` of an earlier call | nothing in it is marked wrong. It sees one table as a whole: not rows that should have come, not one member, not two tables |
| 6 | Turn an incident into a test | a check in `<source>._checks` for what the data can show; a question to the steward or the owner for what a person settles; a stated fact for what you assume meanwhile | from now on measured at every delivery, and readable at any earlier one: how often, since when |

## What the answer tells you

- `failed_after_call`: a finding about the delivery (a key twice, a value that does not convert). Do not loosen the
  build view to get the file in.
- A rule broken that a person **decided**: the data breaks their decision. The rule stands; report it with the rows.
- A rule broken that is **assumed**: it may be the data or the assumption. Say so with the rows. Correcting the
  assumption is a person's move where a figure they rely on changes with it.
- A rule that held before and not now: something changed in the source. Its steward can say what.
- A table that did not change in a delivery that should have brought rows is a finding too.

## Yours, and a person's

Yours: loading, reading the state, and the engineer's judgement whether this delivery is what a delivery of this
source should be.

A person's: the steward says what the source recorded; the owner says what it means for the output, how bad it is,
and whether to go on relying on it. Never yours: changing a rule so that it turns green, overruling a decision,
dropping rows so that a delivery fits. A contract stays accepted while its checks are red; that is its use.

## A second agent, where your client can start one

For the comparison nobody wrote a rule for. It speaks for the data:

> Describe, through the lake's `read` tool only, how `<source>.<table>` differs between
> `AT (VERSION => <before>)` and now: rows by each dimension and period, how each column is filled and
> distributed, how the measures moved. Per difference the query and the number of rows. Do not say what it means or
> whether it is expected. Return the list.

You know how the source delivers, so you interpret: expected, a fact to state, a check to add, or a question.

## What you leave

```sql read
FROM gloss.contract('<contract>'); FROM gloss.checks('<contract>'); FROM gloss.checks('<source>');
FROM gloss.open_questions('<source>'); FROM gloss.open_questions('<contract>');
```

A short report for the owner, in this order: what does not hold on this delivery and since when, each with who
settles it; what you assumed meanwhile; what holds.
