# How this lake works

A DuckDB lake (DuckLake). You write the DuckDB SQL you know. This page says what is
particular here. Names in `<…>` are yours to fill in. After you connect again, read this
page again.

## 1. Two kinds of call

- `read`: statements in one read-only transaction. A temporary table works inside
  the call and is gone after it: each call is its own session. The engine stops a change
  to the lake. Nothing is stored.
- `write`: statements in one transaction, with a `reason`. Who called and why go into the
  lake's history. An engine error stops the whole call and nothing of it is stored.

Nothing is refused but what the engine itself refuses. What is wrong with the data or
with what you stated is shown, in the answer and in the views below.

A failed call answers `{code, engine_error_kind, message, statement_number}`.
`statement`: change the statement, the message is the engine's. `busy`: send the call
again. `deadline`: the call ran too long; make it smaller. `internal`: report it.

## 2. Sources and contracts

A top-level schema is a source or a data contract. Say which in `gloss.schema_comment`.

- A **source** holds tables. Its files land in them. `<source>._build` holds the views
  that read the files, `<source>._checks` its checks.
- A **contract** holds views: the output agreed with its owner. `<contract>._checks`
  holds its checks.

A source, with one file that fills one table by its key:

```sql
INSERT INTO gloss.schema_comment VALUES
  ('<source>', '{"source": {"location": "<where the files come from>", "delivery": "merge"}, "owner": "<owner>"}');
CREATE SCHEMA <source>; CREATE SCHEMA <source>._build; CREATE SCHEMA <source>._checks;
CREATE VIEW <source>._build.<table> AS FROM read_csv('<file>');
COMMENT ON VIEW <source>._build.<table> IS '{"table": ["<source>", "<table>"], "key": ["<key>"]}';
INSERT INTO gloss.load VALUES ('<source>', '<a note on this delivery>');
```

`delivery` is `merge` (a file holds the whole table or its changed rows: rows are
updated, added and removed by the key) or `append` (a file holds new rows; no key).

## 3. A load

A source's files are read into its tables when a load is asked for, and when you change
its build view. A query on a table does not read the file again. To look at a file
before you load it, read it in a `read` call: `FROM read_csv('<file>')`.

```sql
INSERT INTO gloss.load VALUES ('<source>', '<a note on this delivery>');
```

A column that is new in a file is added to the table. A load the engine stops (a key
that is in the file twice, a value that does not convert) leaves the table as it was and
is in `failed_after_call` of the answer.

## 4. What you know is a comment

What you know about a table, a view or a column is a JSON object in its comment. Each
key is a property. `gloss.property` lists the properties and the JSON types of their
values; add a row for a property of your own. A comment replaces the one before, so
state everything that holds.

```sql
COMMENT ON COLUMN <source>.<table>.<column> IS '{"description": "<what it means>", "required": true}';
```

Five properties are filters on a column's values: `required`, `allowed_values`,
`minimum`, `maximum`, `pattern`. `minimum` and `maximum` take a value or another column
of the row: `{"column": "<other column>"}`. Each table and each output view with a
filter has a row view, `<schema>._checks.<table>_checked`: every row, and in `breaks` the
filters it breaks.

```sql read
SELECT unnest(breaks) AS filter, count(*) AS rows FROM <source>._checks.<table>_checked GROUP BY 1;
```

## 5. A check

A check is a view in `_checks` whose rows are what is wrong, with a `check` comment. Run
its query in a `read` before you add it.

```sql
CREATE VIEW <source>._checks.<check> AS SELECT <key> FROM <source>.<table> WHERE <column> IS NULL;
COMMENT ON VIEW <source>._checks.<check> IS '{"check": {"rule": "<the rule in words>", "severity": "major"}}';
```

## 6. A contract

```sql
INSERT INTO gloss.schema_comment VALUES ('<contract>', '{"purpose": "<what it is for>", "owner": "<owner>"}');
CREATE SCHEMA <contract>; CREATE SCHEMA <contract>._checks;
CREATE VIEW <contract>.<output> AS SELECT <key>, <column> FROM <source>.<table>;
COMMENT ON VIEW <contract>.<output> IS '{"grain": "<what one row is>", "key": ["<key>"]}';
COMMENT ON COLUMN <contract>.<output>.<column> IS '{"description": "<what it means>", "required": true}';
```

To pass on only rows that break no filter of the source, read its row view:
`FROM <source>._checks.<table>_checked WHERE len(breaks) = 0`.

## 7. The state is a query

Nothing about the data is kept beside the data. The state of a table, a view or a check
is its query, now or as of a snapshot. An alias comes before `AT`.

```sql read
SELECT count(*) AS rows_found FROM <source>._checks.<check>;
SELECT count(*) AS rows_found FROM <source>._checks.<check> AT (VERSION => <snapshot_id>);
```

A row view (`…_checked`) as of a snapshot gives the filters stated then on the rows of
then.

The answer to a `write` is `{snapshot_id, rows_changed, state_after_call,
failed_after_call}`. `state_after_call` is the state, computed now, of what the call
touched:

- `checks`: for each check the call made or that names a table it touched, the rows it
  finds, or the engine's error.
- `filters_broken`: per table and filter, the rows that break it.
- `facts_not_understood`: a property that is not in `gloss.property`, or a value of
  another type than the property takes.
- `views_broken`: each view above what the call touched that the engine no longer
  accepts, with the engine's error.

Read the rest when you need it. The columns of each read:

| Read | Columns |
|---|---|
| `gloss.fact_now`: every fact as it stands | `schema_name, part, object_name, column_name, property, value, snapshot_id, author, reason` |
| `gloss.term`: a contract's facts and what each rests on | `schema_name, object_name, column_name, property, value, author, reason, decision, basis` |
| `gloss.check_state`: every check and the query that gives its state | `schema_name, part, object_name, rule, severity, run` |
| `gloss.unit`: is a source or contract up to date | `schema_name, last_run, changed, current, waits` |
| `gloss.column_gone`: views that name a dropped or renamed column | `view_name, reads_table, column_name, renamed_to, snapshot_id, author, reason` |
| `gloss.fact_shape`: facts that are not understood | `schema_name, part, object_name, column_name, property, value, author, problem` |
| `gloss.contract_state`: how each contract stands | `contract, terms_decided, terms_measured, terms_assumed, checks, questions_open` |
| `gloss.odcs`: each contract as an Open Data Contract Standard document | `contract, document` |
| `gloss.reads`: what a view reads, through every view between | `schema_name, part, object_name, in_schema, in_part, in_object` |
| `lake.snapshots()`: every change | `snapshot_id, snapshot_time, author, commit_message, changes` |

`part` is `''`, `_build` or `_checks`. A comment on a schema goes into
`gloss.schema_comment` (`schema_name, comment`): the engine takes no `COMMENT ON SCHEMA`.

```sql read
FROM gloss.fact_now; FROM gloss.term; FROM gloss.check_state; FROM gloss.unit; FROM gloss.column_gone;
FROM gloss.fact_shape; FROM gloss.contract_state; FROM gloss.odcs; FROM gloss.reads;
SELECT snapshot_id, snapshot_time, author, commit_message, changes FROM lake.snapshots();
```

## 8. What only a person knows

Do not guess what only a person knows. Write a question, state what you assume
meanwhile, and go on. The `ask` tool puts the open questions before the person.

```sql
INSERT INTO gloss.question (id, subjects, question, evidence, form)
VALUES ('<question id>', [['<source>', '<table>', '<column>']], '<the question, for a person>', '<what you saw in the data>',
  '{"type": "object", "properties": {"<column>": {"type": "string", "title": "<what to settle>", "enum": ["a", "b"], "default": "a"}}}');
```

`form` is optional: the fields to settle as a flat JSON Schema (`string` with or without
`enum`, `number`, `integer`, `boolean`), each `default` being what you assume. The
person's values come back in `gloss.decision.value`. A form in another shape is shown
as a question without one, and the answer is then text in `note` only.

A person's answer is a row in `gloss.decision`. A fact that rests on it names it:
`"decision": "<question id>"`.

```sql read
FROM gloss.question_open;
SELECT question_id, answer, note, value FROM gloss.decision;
```
