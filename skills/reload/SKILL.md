---
name: reload
description: Load the next delivery of a source into a model that already exists and say whether it can be trusted - run each load again, read what changed, what the checks say and which measures moved. Use when new files replaced the old ones, or on a regular refresh.
---

# Reload

Another session built the model. You have the lake and nothing else of
that session. The question is: what did this delivery change, and can
it be trusted?

## Load

Every load of the lake is run again by a row in `gloss.load`
(`doc://glossdb/reference.md`, "Loading a file"):

```sql
SELECT DISTINCT l.source AS load_view, l.subject AS table_kept
FROM gloss.lineage l
WHERE l.source_kind = 'query'
  AND EXISTS (SELECT 1 FROM gloss.lineage f WHERE f.subject = l.source AND f.source_kind = 'file');
```

Many loads may go in one call. The server then brings every table
that reads them up to date and runs the checks.

## Read what the call answers

- `changed`: per table the rows inserted, deleted and updated. A row
  the source no longer delivers is deleted from a table with a key: a
  hard delete, and the count is the only place it shows. Ask of
  each: is this what a delivery of this kind should change? A table of
  history that lost rows, or master data that was rewritten whole, is
  a finding.
- `checks_not_green`: read the rows of each
  (`SELECT * FROM <check view>`), the `critical` ones first. One
  marked `untested` was written in the lake and tested by nobody: say
  so where you report it. The lake's own are among them: a
  stated relationship with rows that find no row on the other side, a
  required column with empty values, a code outside its stated list. Compare with the run before
  (`gloss.check_result`): what is new in this delivery?
- `moved`: the measures that moved furthest. `gloss.drift` has all of
  them. A sum that jumped, a column that became empty, a count of
  distinct codes that grew: look at the rows behind it.

## Find the cause before you report

For a check that is not green or a measure that moved, lineage says
where the values come from: the loaded columns and the stated facts
in them.

```sql
SELECT role, source_kind, source, source_key FROM gloss.lineage
WHERE subject = '<schema>.<table>.<column>';
```

Then compare the loaded table with itself before the load:
`SELECT … FROM <table> AT (VERSION => <snapshot before>)`.

## What you may change

- Add a check where the delivery shows something no check covers
  (the skill `quality`).
- A loaded column that changed its type, or a new text in a column of
  numbers: `gloss.text_shape('<source>.<table>')` shows what it holds.
- A value that belongs to the delivery, such as the date it runs up
  to, is a stated fact; state the new value with its reason.
- Change no rule of the model to make a check green. A rule changes
  when a person decides it: put the question (`gloss.question`).

## Done

Close with a report. For each thing that does not hold in this
delivery: the source, the table, the columns, what is wrong and the
evidence. Then what holds, and what a person must decide.
