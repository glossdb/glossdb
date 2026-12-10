---
name: reload
description: A new delivery of a source has arrived in a lake where a contract already stands. Load it, say how the contract stands on it, and bring what no longer holds to the person who can settle it. Use when new files arrive for a source that is already loaded.
---

# Reload

Data does not wait. The next delivery arrives whether or not the last one passed, so
there is no gate to hold it at. What can be said is how the contract stands on this
delivery, and that is what the people who rely on it need from you.

The craft for this job, with the statements, is `skill://practice/SKILL.md`, sections 5 and 6. Read it
before you look at data, join it, sum it or check it.

## Who you work with

- **The steward of the source**: what arrived, and what the source meant to record.
- **The owner of the output**: what the delivery does to the output, how bad a broken
  rule is, and whether to go on relying on it.

They stated, agreed and decided things before you came. Those are the measure for
this delivery, not your own first impression of the data. Read them first:

```sql read
FROM gloss.contract('<contract>'); FROM gloss.checks('<contract>'); FROM gloss.open_questions('<source>'); FROM gloss.open_questions('<contract>');
SELECT object_name, column_name, property, value, decision, decided, measured FROM gloss.facts('<contract>') WHERE part = '';
```

## What is yours

Loading the delivery, reading what the lake shows about it, and judging as an engineer
whether the delivery is what a delivery of this source should be. Where it is not, you
make that visible and measurable, say what you take it to mean, and ask where you do
not understand it.

## Load, and read the answer

```sql
INSERT INTO <source>._gloss.load VALUES ('<a note on this delivery>');
```

The answer is the state of the contract on this delivery, computed now:

- `failed_after_call`: the engine stopped a load. The table is as it was. That is a
  finding about the delivery; do not loosen the build view to get the file in.
- `load_changed`: per table, the rows that came, went and changed.
- `checks`, `filters_broken`: what was promised and does not hold in this delivery.
- `views_broken`: an output the engine no longer accepts.

A column that changed in the delivery: `gloss.column_impact('<source>', '<table>',
'<column>')` says which outputs carry it and whose rows it decides, before you report.

## What was promised and does not hold

A red check or a broken filter measures a rule someone stated. What it rests on says
what to do with it:

- on a **decided** rule: the data breaks what a person decided. Report it to them
  with the rows. The rule stands.
- on an **assumed** rule or limit: it may be the data, it may be the assumption. Say
  so, with the rows; the first move may be to correct the assumption, and that is a
  person's to make where a result they rely on changes with it.
- **measured** before and not now: something changed in the source. Its steward can
  say what.

## What changed that no rule names

`load_changed` says what the delivery did to each table. For a table that got rows,
its `read` sets the rows that came against the rows that stood, column by column: how
often a column is empty, the share of each value, the typical value, the range.

Nothing in it is marked as wrong. Whether a difference is what this source does from
one delivery to the next, or a change in it, is your judgement as an engineer, from
how the sources were framed when they were loaded (the stated facts on them say). The
read sees one table as a whole: not rows that should have come and did not, not one
part of a table, not what needs two columns or two tables. So read each stated
measure by its dimensions and over time, now and at the snapshot before (the page,
"The model", has the read and lists what is stated as measure, dimension and time).
Read down each member for the periods this delivery brought: rows that are missing,
a level that steps, a column that went empty, a code whose share moved to another. A
table that did not change at all in a delivery that should have brought rows is a
finding too.

What a table was before this delivery: `FROM <source>.<table> AT (VERSION => <snapshot_id>)`,
with the `snapshot_id` of your call.

## Make it managed

For each thing that does not hold, leave it where it cannot get lost:

1. **A check**, where the data can show it: a view that returns the rows. From now on
   it is measured at every delivery and can be read at any earlier one, so the owner
   sees how often and since when. Its severity is your assumption until the owner
   grades it.
2. **A question**, where a person has to decide: to the steward for what the source
   recorded, to the owner for what it means for the output. One point, the rows, the
   readings you see, what each does to a named result.
3. **A stated fact**, where you go on with an assumption meanwhile.

```sql
CREATE OR REPLACE VIEW <source>._checks.<check> AS SELECT <key> FROM <source>.<table> WHERE <column> IS NULL;
COMMENT ON VIEW <source>._checks.<check> IS '{"check": {"rule": "<what must hold>", "severity": "major"}}';
```

What you may not do: change a rule so that a check turns green, overrule a decision,
or drop rows to make a delivery fit.

## What you leave

A report for the owner, short, in this order: what does not hold on this delivery and
since when, each with who has to settle it; what you assumed meanwhile; what holds.
Everything in it is also in the lake. A reader who asks tomorrow whether to rely on
the output finds the answer there, not in your report:

```sql read
FROM gloss.contract('<contract>'); FROM gloss.open_questions('<source>'); FROM gloss.open_questions('<contract>');
```
