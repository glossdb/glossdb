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

The SQL is DuckDB's and no other engine's: its syntax, its functions, its catalog. Two
things fail with a syntax error that points beside the cause and does not name it:

- A name that is also a word of the engine, such as a column called `asof`. Write a
  name in double quotes when you are not sure of it, and always a name that comes from
  a file or from someone else's model: `"<column>"`.
- A column alias without `AS`: write `count(*) AS days`, not `count(*) days`.

For what the engine itself knows of tables, views and columns, read DuckDB's own
catalog: `duckdb_tables()`, `duckdb_views()`, `duckdb_columns()`. It says `schema_name`
and `column_name`, as the views of `gloss` do. `information_schema` says `table_schema`.

## 2. Sources and contracts

A top-level schema is a source or a data contract. Say which in `gloss.schema_comment`.

- A **source** holds tables. Its files land in them. `<source>._build` holds the views
  that read the files, `<source>._checks` its checks.
- A **contract** holds views: the output agreed with its owner. `<contract>._checks`
  holds its checks.

A source, with one file that fills one table by its key:

```sql
INSERT INTO gloss.schema_comment VALUES
  ('<source>', '{"source": {"location": "<where the files come from>", "delivery": "full"}, "owner": "<owner>"}');
CREATE SCHEMA <source>; CREATE SCHEMA <source>._build; CREATE SCHEMA <source>._checks;
CREATE VIEW <source>._build.<table> AS FROM read_csv('<file>');
COMMENT ON VIEW <source>._build.<table> IS '{"table": ["<source>", "<table>"], "key": ["<key>"]}';
INSERT INTO gloss.load VALUES ('<source>', '<a note on this delivery>');
```

`delivery` says what a file is:

| `delivery` | A file holds | Rows already in the table | `key` |
|---|---|---|---|
| `full` | the whole table | changed where the file differs, removed where the file no longer has them | needed |
| `patch` | only new and changed rows | changed where the file has them, the others kept; a patch cannot say that a row is gone | needed |
| `append` | new rows, as in a log | never touched | not used by the load |

The `key` is the stated identity of a row: the columns that say which thing a row is
about. It is a fact you state, and it can be wrong. A `full` or `patch` file that holds
a key twice is not loaded, the first time as later: either the file has a duplicate or
the key names too few columns.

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

Six properties are filters on a column's values: `required`, `allowed_values`,
`minimum`, `maximum`, `pattern`, `references`. `minimum` and `maximum` take a value or
another column of the row: `{"column": "<other column>"}`. `references` states a
relationship: `{"table": "<schema>.<table>", "column": "<column>"}` says that a value of
this column is a value of that one, and a row whose value finds none breaks it. Each table and each output view with a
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
failed_after_call}`. `rows_changed` names each statement that changed rows, by its number
from 1. The server's work after a call (a load, a row view) commits snapshots of its own,
author `server`, so the ids of your calls are not consecutive. `state_after_call` is the state, computed now, of what the call
touched:

- `load_changed`: for each table of a source you asked a load for, the rows that came,
  went and changed, the columns in which the changed rows differ, and `read`: the
  statement that sets the rows that came against the rows that stood (below).
- `tables`: for each table and output the call touched, its `rows` and how many
  `filters_stated` it has, or the engine's error when it cannot be read to the end. A
  load's tables are here with the rows it loaded.
- `checks`: for each check the call made or that names a table it touched, the rows it
  finds, or the engine's error.
- `filters_broken`: per table and filter, the rows that break it. A table with filters
  stated and no entry here holds them all. A stated `key` is watched like a filter, on
  a table and on an output: `key: repeats` counts the rows whose key another row has.
- `facts_not_understood`: a property that is not in `gloss.property`, or a value of
  another type than the property takes.
- `views_broken`: each view above what the call touched that the engine no longer
  accepts, with the engine's error.

Read the rest when you need it. The columns of each read:

| Read | Columns |
|---|---|
| `gloss.fact_now`: every fact as it stands | `schema_name, part, object_name, column_name, property, value, snapshot_id, author, reason` |
| `gloss.term`: a contract's facts and what each rests on | `schema_name, object_name, column_name, property, value, author, reason, decision, basis` |
| `gloss.check_state`: every check and the query that gives its state | `schema_name, part, object_name, rule, severity, sql` |
| `gloss.build_state`: is what the server built for a source or contract up to date (`changed_snapshot_id` is the last change only while it is not) | `schema_name, built_snapshot_id, changed_snapshot_id, up_to_date, reads_out_of_date` |
| `gloss.column_gone`: views that name a dropped or renamed column of what they read (`in_…`) | `schema_name, part, object_name, in_schema, in_part, in_object, column_name, renamed_to, snapshot_id, author, reason` |
| `gloss.fact_shape`: facts that are not understood | `schema_name, part, object_name, column_name, property, value, author, problem` |
| `gloss.contract_state`: how each contract stands | `schema_name, terms_decided, terms_measured, terms_assumed, checks, questions_open` |
| `gloss.odcs`: each contract as an Open Data Contract Standard document | `schema_name, document` |
| `gloss.reads`: what a view reads, through every view between | `schema_name, part, object_name, in_schema, in_part, in_object` |
| `lake.snapshots()`: every change | `snapshot_id, snapshot_time, author, commit_message, changes` |

Reads on a table, for measuring before you assume. Each takes a table by its name in
quotes and a column by its name.

| Read | Gives |
|---|---|
| `gloss.value_overlap('<schema>.<table>', <column>, '<schema>.<table>', <column>)` | how far two columns hold the same values: `a_values`, `b_values`, `shared_values`, `a_rows_outside`, a few values of each side alone, and the most rows one value has on each side (`a_most_rows_per_value`, `b_most_rows_per_value`): 1 and 1 is one to one, 1 and more is one to many, more on both is many to many |
| `gloss.orphans('<schema>.<table>', <column>, '<schema>.<table>', <column>)` | the values of the first column the second does not hold, with their rows |
| `gloss.key_candidate('<schema>.<table>')` | the columns filled in every row with no value twice |
| `gloss.key_repeats('<schema>.<table>', <column>)` | the keys that occur more than once; several columns in brackets |
| `gloss.load_change('<schema>.<table>', <from snapshot>, <to snapshot>)` | what a load brought, against what stood: see below |
| `gloss.text_shape('<schema>.<table>')` | per text column: how many values read as empty, as a number, as a date by family of formats, and the commonest shapes of the rest |
| `gloss.empty_texts()` | the texts that stand for no value in a file, for `nullstr` |

```sql read
FROM gloss.key_candidate('<source>.<table>');
FROM gloss.key_repeats('<source>.<table>', <key>);
FROM gloss.text_shape('<source>.<table>');
FROM gloss.value_overlap('<source>.<table>', <column>, '<source>.<table>', <column>);
```

`gloss.load_change` compares the rows a table got between two snapshots with the rows
it had, column by column. The answer to a load gives the statement with its snapshots
filled in. One line per column and kind:

| `line` | Says | For |
|---|---|---|
| `empty` | the share of rows where the column is empty | every column |
| `share of a value` | how often each value occurs | a column with at most 30 values |
| `typical value` | the median | a number |
| `range` | lowest to highest | a number, a date |

What you stated decides: a column with a `unit` is an amount (typical value, range), a
column with `allowed_values` or `references`, or in the stated `key`, is a code (shares).
Without either, the
column's type decides, so a code stored as a number gets a typical value that means
nothing: state what the column is. `before` and `in_what_came` hold the two sides,
`difference` is between 0 and 1, and within each kind of line the biggest comes first.
No line is marked as wrong: you judge. It does not show rows that should have come
and did not, a change in one part of a table, or what needs two columns or two tables.

`part` is `''`, `_build` or `_checks`. A comment on a schema goes into
`gloss.schema_comment` (`schema_name, comment`): the engine takes no `COMMENT ON SCHEMA`.

```sql read
FROM gloss.fact_now; FROM gloss.term; FROM gloss.check_state; FROM gloss.build_state; FROM gloss.column_gone;
FROM gloss.fact_shape; FROM gloss.contract_state; FROM gloss.odcs; FROM gloss.reads;
SELECT snapshot_id, snapshot_time, author, commit_message, changes FROM lake.snapshots();
```

## 8. What only a person knows

Do not guess what only a person knows. Write a question, state what you assume
meanwhile, and go on. The `ask` tool puts the open questions before the person.

```sql
INSERT INTO gloss.question (question_id, subjects, question, evidence)
VALUES ('<question id>', [['<source>', '<table>', '<column>']], '<the question, for a person>', '<what you saw in the data>');
```

A person's answer is a row in `gloss.decision`. A fact that rests on it names it:
`"decision": "<question id>"`.

```sql read
FROM gloss.question_open;
SELECT question_id, answer, note, value FROM gloss.decision;
```
