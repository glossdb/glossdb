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

## Compare with the load before

```sql read
SELECT count(*) AS rows_now FROM <source>.<table>;
SELECT count(*) AS rows_before FROM <source>.<table> AT (VERSION => <snapshot_id>);
SELECT count(*) AS rows_found_before FROM <source>._checks.<check> AT (VERSION => <snapshot_id>);
```

Ask of each difference: is this what a delivery of this kind should
change? A row the source no longer delivers is deleted from a table
with a key. A table of history that lost rows, or master data that was
rewritten whole, is a finding. A check that found nothing before and
finds rows now is new in this delivery.

The rows that broke a filter before this load: the row view
(`…_checked`) `AT (VERSION => …)`. It gives the filters stated then on
the rows of then.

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
