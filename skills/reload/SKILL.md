---
name: reload
description: Load the next delivery of a source into a model that already exists and say whether it can be trusted - ask for the load, read what the answer shows, compare with the load before. Use when new files arrived for a source that is already built.
---

# Reload

Another session built the model. You have the lake and nothing else of
that session. The question is: what did this delivery change, and can
it be trusted?

## Load

A source's files are read again by a row in `gloss.load`. Several
sources may go in one call.

```sql
INSERT INTO gloss.load VALUES ('<source>', '<a note on this delivery>');
```

Note the `snapshot_id` of the answer: the tables as they were before
this load are read `AT (VERSION => <that snapshot_id>)`.

## Read what the call answers

- `state_after_call.load_changed`: per table of the source, the rows
  that came, went and changed, and the columns in which the changed
  rows differ. Read it first: it says what this delivery did.
- `failed_after_call`: a load the engine stopped, with its message. The
  table is as it was. A key that is in the file twice and a value that
  does not convert are findings about the delivery: report them, do
  not loosen the build view to get the file in.
- `state_after_call.checks`: the checks that name a table the load
  filled, with the rows each finds. Read the rows of those that find
  any, the `critical` ones first (`severity` in `gloss.check_state`).
- `state_after_call.filters_broken`: per table and filter, the rows
  that break it. The row view has the rows.
- `state_after_call.views_broken`: a view the engine no longer accepts,
  for example because a column is gone from the delivery.

A check of a contract that reads the source through an output is not in
the answer: run its query (`sql` in `gloss.check_state`).

## What the delivery changed

Go through `load_changed` table by table and ask of each line: is this
what a delivery of this kind should do?

- **Nothing came** for a table that gets rows every time: the delivery
  is stale or incomplete. A finding.
- **Rows went**: a row the source no longer delivers is removed from a
  table that is delivered in full. A table of history that lost rows
  is a finding.
- **Rows changed**: `columns_changed` names the columns. History that
  was rewritten, or master data that changed in most rows at once, is
  a finding. Look at a few rows before and after:
  `FROM <source>.<table> AT (VERSION => <snapshot_id>)`.
- **Rows came**: run the statement in `read`. It sets the rows that
  came against the rows that stood, column by column, the biggest
  differences first within each kind of line:

  | Line | A finding when |
  |---|---|
  | `empty` | a column that was filled is empty in what came, or the reverse |
  | `share of a value` | a code is gone, new, or takes over from another |
  | `typical value` | an amount is of another size: a unit, a scale, a rate applied twice |
  | `range` | dates after today or long ago, an amount outside what was seen |

  No line is marked as wrong. Read the first lines of each kind and
  decide. A difference that the calendar explains (a season, a new
  year) is none.

The read looks at one table as a whole. It does not show:

- rows that should have come and did not. Count the rows per period,
  by the column that holds it, or by the month of a date
  (`date_trunc('month', "<date column>")`):
  ```sql read
  SELECT <column> AS period, count(*) AS rows FROM <source>.<table> GROUP BY 1 ORDER BY 1;
  ```
  A period with far fewer rows than the same period a year before, or
  than its neighbours, is a finding.
- a change in one part of the table, such as one site or one code.
  Where a table mixes several senders, compare by sender:
  `SELECT <sender>, <measure> ... AT (VERSION => <snapshot_id>)` beside
  the same read now.
- what needs two columns or two tables: a total that no longer agrees
  with its parts, a key that no longer finds its row. Those are the
  checks and the stated relationships; the answer has them.

A check that found nothing before and finds rows now is new in this
delivery: `SELECT count(*) FROM <source>._checks.<check> AT (VERSION => <snapshot_id>)`.
The rows that broke a filter before this load: the row view
(`…_checked`) `AT (VERSION => …)`.

## What you may change

- Add a filter or a check where the delivery shows something nothing
  covers (the skill `quality`).
- A column that is new in the file is added to the table. Say what it
  means, or ask.
- A value that belongs to the delivery, such as the date it runs up to,
  is a stated fact; state the new value with its reason.
- Change no rule of the model to make a check green. A rule changes
  when a person decides it: put the question (`gloss.question`).

## Done

Close with a report. For each thing that does not hold in this
delivery: the source, the table, the columns, what is wrong and the
evidence. Then what holds, and what a person must decide.
