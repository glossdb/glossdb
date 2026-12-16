# The lake, to look up

What each call takes and answers, where things go, the vocabulary and every read with its columns. Not to be read
through: a skill names the section it needs. Names in `<…>` are yours to fill in.

## 1. Two kinds of call

- `read`: statements in one read-only transaction. A temporary table works inside
  the call and is gone after it: each call is its own session. The engine stops a change
  to the lake. Nothing is stored.
- `write`: statements in one transaction, with a `reason`. Who called and why go into the
  lake's history. An engine error stops the whole call and nothing of it is stored.

Nothing is refused but what the engine itself refuses, with one exception: what
creates something (`CREATE …`) enters the lake only when the server can read the
statement, and a view only when the server can also read what each of its columns
comes from. A few forms the engine accepts are not read: write `SELECT … FROM`, not
`FROM` first, in `CREATE TABLE … AS`, and name the columns where a star expression is
not taken. Where it cannot read, the call fails with `statement`, without an
`engine_error_kind`: the message says what could not be read and what to do, and
nothing of the call was stored. What is wrong with the data or with what you stated
is never refused: it is shown, in the answer and in the views below.
A view or a macro names every table, view and macro of the lake with its schema, `<schema>.<name>`, also one beside it,
and a macro does not have the name of a function of DuckDB (`upper`); otherwise the call fails the same way.

A failed call answers `{code, engine_error_kind, message, statement_number}`.
`statement`: change the statement, the message is the engine's, or the server's for a
view it could not read. `busy`: the server had
no free connection and nothing of the call ran; send it again. `deadline`: the call ran
too long; make it smaller. `internal`: report it. A writing call that is answered
without a `code` is committed, also where `failed_after_call` names something the
server could not do after it: do not send it again.

The SQL is DuckDB's and no other engine's: its syntax, its functions, its catalog. Two
things fail with a syntax error that points beside the cause and does not name it:

- A name that is also a word of the engine, such as a column called `asof`. Write a
  name in double quotes when you are not sure of it, and always a name that comes from
  a file or from someone else's model: `"<column>"`.
- A column alias without `AS`: write `count(*) AS days`, not `count(*) days`.

`unnest(...)` in a select list cannot be grouped with `GROUP BY ALL` ("Cannot group on
an UNNEST"): name its position, `GROUP BY 1`, or unnest in a subquery first.

An answer to `read` holds up to 1,000 rows of one statement and about 60,000
characters in all. Where a statement returns more, the rest is not fetched and `cut`
in the answer names the statement and the rows it answered: nothing is hidden without
a word. Aggregate, filter, or page with `LIMIT` and `OFFSET` on an `ORDER BY`. One
row that is larger by itself (a whole file from `read_text`) is cut the same way:
read a part of it with `substr`.

A row is an object by column name, in the statement's order. A name the result has twice
keeps both columns, the second as `<name>_1`, as the engine names it where the
statement is read as a table. A whole number and a `DOUBLE` are JSON
numbers; a `DECIMAL` is the engine's text, digit for digit (`"1.50"`), and so are a date,
a time, `nan` and `inf`. A list and a struct are nested JSON.

For the tables and views of the lake and their columns with types, read
`gloss.objects` and `gloss.columns`: each row has its `schema_name` and its `part`, and
no view is bound to answer. DuckDB's own catalog (`duckdb_tables()`, `duckdb_views()`,
`duckdb_columns()`, `information_schema`) names a part of a schema (`_build`,
`_checks`, `_gloss`) without the schema it belongs to, so two sources look alike
there; and it binds every view it lists, unless you name the view (`table_name =
'<view>'`).

The engine's own extensions, such as `spatial` for coordinates, are loaded when the
server is started with them (its init file, `LOAD spatial`). Where the engine answers that a
function exists in an extension that is not loaded, the server was started without it:
say so to the person who runs it. A view built on a `LOAD` of your own fails after the
next start. Where the engine answers that file system operations are disabled by
configuration, this server reads and writes only the places it was started with: the
file, the address or the extension you named is not among them, and no call changes that.

## 2. Sources and outputs

A top-level schema is a source or an output. Each has an owner and a contract: what is
stated on it and its tables or views, which its owner accepts. Say which it is in its
`<schema>._gloss.schema_comment`.

- A **source** holds tables. Its files land in them. `<source>._build` holds the views
  that read the files, `<source>._checks` its checks.
- An **output** holds views: what its owner asked for, built on sources. `<output>._checks`
  holds its checks.
- `<schema>._gloss` holds what the lake keeps about this one source or output and
  the engine has no place for: what is stated on the schema itself (`schema_comment`),
  its loads (`load`), the questions about it and their answers (`question`, `decision`,
  `remark`), and what the server did for it (`result`, and `rejected`: the lines of a
  file a load left out). What a view reads,
  column by column, is not kept there: the server keeps it in memory, and `gloss.column_lineage` reads it. The server adds it in
  the call that creates the schema: the statements after `CREATE SCHEMA` can write
  there. Rows are only inserted; who wrote a row, when and why is its snapshot's.
  Each of these tables is read like any other, `<schema>._gloss.<table>`, with
  `snapshot_id` and `rowid` beside its columns. No read goes over every schema:
  what is kept about a source or output is asked for by its name.

A source, with one file that fills one table by its key:

```sql
CREATE SCHEMA <source>; CREATE SCHEMA <source>._build; CREATE SCHEMA <source>._checks;
INSERT INTO <source>._gloss.schema_comment VALUES
  ('{"source": {"location": "<where the files come from>", "delivery": "full"}, "owner": "<owner>"}');
CREATE VIEW <source>._build.<table> AS FROM read_csv('<file>');
COMMENT ON VIEW <source>._build.<table> IS '{"table": ["<source>", "<table>"], "key": ["<key>"]}';
INSERT INTO <source>._gloss.load VALUES ('<a note on this delivery>');
```

A schema is dropped with its parts: `DROP SCHEMA <schema> CASCADE`.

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

**A key of several columns.** Where no column alone says which thing a row is, the key is the fewest columns that
say it together. Start with the column the thing is known by. `gloss.key_repeats` lists the values several rows
share: look at what differs between those rows, add the column that says why they are different things, and ask again
with both, until nothing repeats. Then try without each column: one that is not needed goes. A column that only
happens to differ, such as a measure, makes the rows unique and does not say what they are.

A table that stands needs the column before its key can name it, with a value in each row: the load compares the rows
that stand by it. With `full`, where the old key does not repeat in the delivery, one load with the column in the build
view and the old key fills it; where it does, add the column with `ALTER TABLE`, and the next load replaces the rows.
With `patch`, a delivery reaches only the rows it holds: add the column and fill it in every row that stands before the
key names it, or a row without it stays beside its new version.

## 3. A load

A source's files are read into its tables when a load is asked for, and when you change
its build view. A query on a table does not read the file again. To look at a file
before you load it, read it in a `read` call: `FROM read_csv('<file>')`.

```sql
INSERT INTO <source>._gloss.load VALUES ('<a note on this delivery>');
```

A column that is new in a file is added to the table. A load the engine stops (a key
that is in the file twice, a value that does not convert) leaves the table as it was and
is in `failed_after_call` of the answer.

### Reading a text file

A database or a Parquet file brings its types. A CSV file does not, so its build view
types it. Look at the file once as text, in a `read` call:

```sql read
SELECT count(<column>) AS filled, count(TRY_CAST(<column> AS DOUBLE)) AS numbers,
       count(TRY_CAST(<column> AS DATE)) AS iso_dates, count(try_strptime(<column>, '%d/%m/%Y')) AS day_first
FROM read_csv('<file>', all_varchar = true);
```

What DuckDB's reader takes: `types = {'<column>': 'VARCHAR'}` to keep digits as text,
`nullstr = [...]` for texts that stand for no value (`gloss.empty_texts()`),
`decimal_separator = ','`, and `try_strptime(x, '<format>')` for a date format, several
with `coalesce`. A value that does not convert stops the load; the table stays as it
was and the engine's message is in `failed_after_call`. The same holds for drift
between a delivery and its table: a value that does not fit the type the column has
since its first delivery (1.5 into a whole number), or a stated key with a column the
table does not have. Cast in the build view to the type the table has, or change the table.

With `store_rejects = true` the reader leaves a line out that does not fit (a value
that does not convert, too few or too many columns) and loads the others:

```sql
CREATE OR REPLACE VIEW <source>._build.<table> AS FROM read_csv('<file>', store_rejects = true);
```

The answer to the load counts them per table (`rows_rejected` in `load_changed`), and
`gloss.rejected('<source>')` lists them: the file, the line's number and text, the
column and the engine's message. The reader rejects against the types it reads with, so
give them (`columns`, `types`); a cast written in the view still stops the load. A line left
out is not in the table, so no filter and no check sees it.


## 4. What you know is a comment

What you know about a table, a view or a column is a JSON object in its comment. Each
key is a property. `gloss.vocabulary` lists the properties, the JSON types of their
values and what each means; it is one for the whole lake. Add a row for a property of
your own. A comment replaces the one before, so
state everything that holds. A fact holds by name: a view you replace keeps its facts,
and a fact on a column ends when the view no longer has that column.

```sql
COMMENT ON COLUMN <source>.<table>.<column> IS '{"description": "<what it means>", "required": true}';
```

### The model: what a table and a column are

State how you read a table, so that the next agent and every check can build on it:

| On | Property | Says |
|---|---|---|
| a table or view | `grain` | what one row is |
| | `key` | the columns that identify a row |
| | `role` | `fact`: events or states, carrying numbers. `dimension`: what facts refer to (an item, a site, a calendar). `bridge`: pairs of two dimensions |
| a fact | `fact_type` | `transaction`: an event, rows are only added. `periodic snapshot`: a thing in a period, a level. `accumulating snapshot`: a process, its row updated as it moves on |
| a table with history | `validity` | the columns a row holds from and to: `{"from": "<column>", "to": "<column>"}` |
| a dimension | `hierarchy` | its columns from the finest level to the coarsest |
| a column | `role` | `key`: identifies the row or points to another table. `measure`: a number one calculates with. `dimension`: a code or name one groups by. `time`: when the row's event happened. `attribute`: the rest |
| a measure | `unit` | the unit of the number |
| | `additivity` | `additive`: adds up over everything. `semi-additive`: a level at a point in time (stock, headcount), adds across members and not across periods. `ratio`: divide again from its parts. `non-additive`: a distinct count, a median |
| a column of codes | `codes` | what each code means: `{"<code>": "<meaning>"}` |
| any column | `empty_means` | what an empty value says: `unknown`, `not applicable`, `zero` or `not yet` |
| | `derivation` | how the value is made from what was delivered: a conversion, a mapping, a formula. No counts |
| | `classification` | how sensitive it is: `public`, `internal`, `confidential` or `personal` |

A measure is read by its dimensions and over time. This one read shows most of what a
table as a whole hides: a period without rows, a level that shifts, a column that goes
empty, a member that is off the others.

```sql read
SELECT <period> AS period, <dimension> AS member, count(*) AS rows, count(<measure>) AS filled,
       sum(<measure>) AS total, median(<measure>) AS typical
FROM <source>.<table> GROUP BY ALL ORDER BY member, period;
```

What of the model nobody stated yet (`property` is what is missing): for each table of a
source and each view of an output, what one row is, its key and whether it is a fact or a
dimension. For each column of an output's view, and each column of a source's table that a
view names: a number without a role, and a measure without its unit or additivity; for the
table's column also what it records (`description`). A column of a table no view names is
not listed: it is described when something reads it. Not every column needs a role: a text or a date is read
rightly without one. A number is not: nobody can tell whether to sum it.

```sql read
FROM gloss.unspecified('<source>') ORDER BY ALL;
```

What is stated as a measure, a dimension or a time column in a source:

```sql read
SELECT object_name, column_name, value->>'$' AS role FROM gloss.facts('<source>')
WHERE property = 'role' AND column_name <> '' ORDER BY ALL;
```

Six properties are filters on a column's values: `required`, `allowed_values`,
`minimum`, `maximum`, `pattern`, `references`. `minimum` and `maximum` take a value or
another column of the row: `{"column": "<other column>"}`. `references` states a
relationship: `{"table": "<schema>.<table>", "column": "<column>"}` says that a value of
this column is a value of that one, and a row whose value finds none breaks it. Each table and each view of an output with a
filter or a key stated has a row view, `<schema>._rows.<table>`: every row, in `breaks` the
filters it breaks and in `left_out` those of them that leave the row out of an output.

A filter that finds a row has detected something; it has not judged it. By itself it
marks the row and the row passes on: a marked row may be a fault, a case the rule did
not foresee, or a rule that is wrong. Which of these it is, is found by looking at rows
the rule finds beside rows it does not, and what is done about it is the owner's to
decide. Where the decision is that such rows do not belong in an output, state it where
the rule is stated, with the decision it rests on: `"leave_out": ["minimum"]` on the
column names its filters, `"leave_out": ["key"]` on the table the rows whose key repeats.

The part `_rows` is the server's, made with the schema. A row view is written when a
first rule is stated on its table, written anew when a rule changes, and goes when its
table or view goes.

```sql read
SELECT unnest(breaks) AS filter, count(*) AS rows FROM <source>._rows.<table> GROUP BY 1;
```

### The row view of a table

```sql read
SELECT unnest(breaks) AS filter, count(*) AS rows FROM <source>._rows.<table> GROUP BY 1;
FROM <source>._rows.<table> WHERE len(breaks) > 0 LIMIT 20;
```

A limit you chose is still yours: the row view shows that a value lies outside it, not
that the limit is right. A date is not a code: do not list its values as allowed values.

## 5. A check

A check is a view in `_checks` whose rows are what is wrong, with a `check` comment. Run
its query in a `read` before you add it.

One check is one rule on one table or one view of an output. The same rule on a second table is a
second check: each is red or green by itself, counts by itself in the contract's state,
and names the one table whose owner has to act. A rule between two tables (a
relationship, a total against its source) reads those two. Do not stack tables with
`UNION ALL` to make one check of many: such a check is red for all of them when one
breaks, and nobody can tell from it which.

```sql
CREATE VIEW <source>._checks.<check> AS SELECT <key> FROM <source>.<table> WHERE <column> IS NULL;
COMMENT ON VIEW <source>._checks.<check> IS '{"check": {"rule": "<the rule in words>", "severity": "major", "dimension": "completeness"}}';
```

`dimension` is what the check measures: `uniqueness`, `completeness`, `conformity`,
`consistency`, `accuracy`, `timeliness` or `coverage`. `gloss.checks('<output>')` gives it, so
a contract's quality can be read dimension by dimension.

## 6. An output and its contract

```sql
CREATE SCHEMA <output>; CREATE SCHEMA <output>._checks;
INSERT INTO <output>._gloss.schema_comment VALUES ('{"purpose": "<what it is for>", "owner": "<owner>"}');
CREATE VIEW <output>.<view> AS SELECT <key>, <column> FROM <source>.<table>;
COMMENT ON VIEW <output>.<view> IS '{"grain": "<what one row is>", "key": ["<key>"]}';
COMMENT ON COLUMN <output>.<view>.<column> IS '{"description": "<what it means>", "required": true}';
```

A view that leaves out what was decided to be left out reads the row view,
`FROM <source>._rows.<table> WHERE len(left_out) = 0`, and what it left out
is counted by rule, each with the decision behind it:

```sql read
SELECT unnest(left_out) AS rule, count(*) AS rows FROM <source>._rows.<table> GROUP BY 1;
```

A row a view loses any other way, in a `WHERE` of its own or a join, is counted
nowhere: a check that sets the view's rows and sums against the source's finds it.

## 7. The state is a query

Nothing about the data is kept beside the data. The state of a table, a view or a check
is its query, now or as of a snapshot. An alias comes before `AT`.

```sql read
SELECT count(*) AS rows_found FROM <source>._checks.<check>;
SELECT count(*) AS rows_found FROM <source>._checks.<check> AT (VERSION => <snapshot_id>);
```

A row view (`<schema>._rows.<table>`) as of a snapshot gives the filters stated then on the rows of
then.

The answer to a `write` is `{snapshot_id, rows_changed, state_after_call,
failed_after_call}`. `rows_changed` names each statement that changed rows, by its number
from 1. The server's work after a call (a load, a row view) commits snapshots of its own,
author `server`, so the ids of your calls are not consecutive. `state_after_call` is the state, computed now, of what the call
changed. What is run follows from that: rows of a table changed, so its filters and the
checks that read it are run; a check was made, so that check is run; another view was
made or a fact stated, so no data is read:

- `load_changed`: for each table of a source you asked a load for, the rows that came,
  went and changed, the columns in which the changed rows differ, and `read`: the
  statement that sets the rows that came against the rows that stood (below).
  `rows_rejected`: the lines the reader left out, where the build view reads with
  `store_rejects = true`; `gloss.rejected('<source>')` lists them.
  A table whose delivery changed nothing is listed with zeros. A load that lists no
  table at all read no file: the schema you named is no source (names are compared
  as written, `'R'` is not `r`), or it has no build view.
- `tables`: for each table whose rows the call changed, its `rows` and how many
  `filters_stated` it has. A load's tables are here where the delivery changed a row.
  Each view of an output above such a table is here too, read to the end: its `rows`, or the
  engine's `error` where a value of the new rows cannot be computed (a text that is
  no date). The engine still accepts such a view, so it is not in `views_broken`.
- `checks`: for each check the call made or replaced, and each check that reads a
  table whose rows it changed or a view it replaced, through any views between: the rows it finds, or the
  engine's error. A view is not read when you make it: read it, or wait for the
  next load, which does.
- `filters_broken`: per table and filter, the rows that break it: where rows changed,
  where you replaced the view, and where you stated a filter or a key. A table with filters
  stated and no entry here holds them all. A stated `key` is watched like a filter, on
  a table and on a view: `key: repeats` counts the rows whose key another row has.
- `facts_not_understood`: a property that is not in `gloss.vocabulary`, or a value of
  another type than the property takes.
- `views_broken`: each view the call made or changed, and each view above something it
  changed, that the engine no longer accepts, with the engine's error.

Read the rest when you need it. A read with brackets is a table macro: `DESCRIBE` does not know it, and its
parameters are in `duckdb_functions()` (`schema_name = 'gloss'`, `parameters`). The columns of each read:

| Read | Columns |
|---|---|
| `gloss.schemas`: every schema by its parts: a source or output has `part` `''` | `schema_id, schema_name, part` |
| `gloss.objects`: every table, view and macro of the lake, by schema and part; `kind` is `table`, `view`, `table macro` or `scalar macro` | `object_id, kind, schema_name, part, object_name, snapshot_id` |
| `gloss.columns`: their columns with types, in order | `schema_name, part, object_name, column_name, column_order, column_type, kind` |
| `gloss.facts('<schema>')`: every fact of a source or output as it stands, on the schema, its tables and views and their columns. What it rests on is two things side by side. `decided`: a person stated it, or it names the `decision` a person gave on a question about this very table, view or column (the question lists it in `subjects` and is no `proposal`: looking at an output settles its columns and their names, nothing stated on them). `measured`: the lake watches it at every change: a stated filter or a `key`, whose breaking rows the row view marks, or a check. Neither: your assumption. `value` is JSON as it was stated: compare a text as `value->>'$' = '<text>'`, read a list with `value->>0` or `from_json`. `problem` is set where the fact is not understood: a property the vocabulary does not know, or a value of the wrong JSON type | `schema_name, part, object_name, column_name, property, value, snapshot_id, author, reason, decision, decided, measured, problem` |
| `gloss.checks('<schema>')`: every check of a source or output and the query that gives its state | `schema_name, part, object_name, rule, severity, dimension, sql` |
| `gloss.broken_views('<schema>')`: the views of a source or output that name a dropped or renamed column of a table they read (`in_…`) | `schema_name, part, object_name, in_schema, in_part, in_object, column_name, renamed_to, snapshot_id, author, reason` |
| `gloss.contract('<schema>')`: how the contract of a source or an output stands. `status` is `active` where a person stated `"status": "active"` on the schema and it still stands, else `draft`; what an agent states there does not count, and a delivery never changes it. `accepted_by` is that person. `changed_since`: the tables, views and columns of it stated or written after that | `schema_name, status, accepted_by, accepted_snapshot, changed_since, terms_decided, terms_measured, terms_assumed, checks, questions_open` |
| `gloss.odcs('<schema>')`: the contract of a source or an output as an Open Data Contract Standard document | `schema_name, document` |
| `gloss.open_questions('<schema>')`: the questions of a source or output nobody decided yet | `schema_name, question_id, subjects, question, evidence, form, proposal, asked_by, snapshot_id, remarks` |
| `gloss.results('<schema>')`: the newest outcome of each load and row view of a source or output; `error` is set where the server could not do it, also when that was in an earlier call | `schema_name, kind, part, object_name, column_name, measure, value, error, built_snapshot_id` |
| `gloss.rejected('<source>')`: the lines of its files the newest load of each build view left out, as they stood in the file, with the engine's reason. Every load's lines are in `<source>._gloss.rejected`, by `built_snapshot_id` | `schema_name, part, object_name, file, line, column_name, error_type, csv_line, error_message, built_snapshot_id` |
| `gloss.upstream('<schema>', '<view>')`: everything a view, a macro or a table the server fills depends on, through everything between, down to the build views that read a source's files; `distance` 1 is what its text names, or for a table the view that fills it. A name the lake no longer has is there without a `kind`. For a view in a part add `of_part := '_checks'`; where a table and a macro share the name, `of_kind := 'table macro'` | `schema_name, part, object_name, kind, distance` |
| `gloss.downstream('<schema>', '<table, view or macro>')`: everything that depends on it, the same way | `schema_name, part, object_name, kind, distance` |
| `gloss.unspecified('<schema>')`: what of the model nobody stated yet | `schema_name, object_name, column_name, property` |
| `gloss.column_lineage('<schema>', '<view>')`: where a view's columns come from. Per output column the table columns its value is made from, through every view, macro and table an output fills, and across schemas (`basis` `value`); it ends at a source's table; with an empty `column_name`, the table columns that decide which rows the view has, by its joins, filters and groups and those of the views it reads, and `*` for each table whose rows it reads (`basis` `rows`). A row that names a view with an empty `in_column` ends there: at constants written into that view, or at a build view that reads a file. A row with `basis` `not read` names a view on the way with a place in its query that is not followed to a table, the place in `in_column`: the lineage is not whole there. For a view in a part add `of_part := '_checks'` | `column_name, basis, in_schema, in_part, in_object, in_column, distance` |
| `gloss.column_impact('<schema>', '<table>', '<column>')`: what rests on a column of a table, or of a view of constants: the columns of views, and of the tables they fill, made from it (`basis` `value`) and, with an empty `column_name`, the views whose rows it decides (`basis` `rows`); `basis` `not read`, once per view: a view above with a place not followed to a table | `schema_name, part, object_name, column_name, basis, distance` |
| `lake.snapshots()`: every change | `snapshot_id, snapshot_time, author, commit_message, changes` |

Reads on a table, for measuring before you assume. Each takes a table by its name in
quotes and a column by its name.

| Read | Gives |
|---|---|
| `gloss.value_overlap('<schema>.<table>', <column>, '<schema>.<table>', <column>)` | how far two columns hold the same values: `a_values`, `b_values`, `shared_values`, `a_rows_outside`, a few values of each side alone, and the most rows one value has on each side (`a_most_rows_per_value`, `b_most_rows_per_value`): 1 and 1 is one to one, 1 and more is one to many, more on both is many to many |
| `gloss.orphans('<schema>.<table>', <column>, '<schema>.<table>', <column>)` | the values of the first column the second does not hold, with their rows |
| `gloss.key_candidate('<schema>.<table>')` | the columns filled in every row with no value twice |
| `gloss.key_repeats('<schema>.<table>', <column>)` | the keys that occur more than once; several columns as a row, `(<column>, <column>)` |
| `gloss.load_change('<schema>.<table>', <from snapshot>, <to snapshot>)` | what a load brought, against what stood: see below |
| `gloss.text_shape('<schema>.<table>')` | per text column: how many values read as empty, as a number, as a date by family of formats, and the commonest shapes of the rest |
| `gloss.slices('<schema>.<table>')` | a table or view by its categories: for each column with about 30 values or fewer (counted approximately; `most := <n>` for another limit), each value as `member` with its `rows`; an empty value is a member. `per := <column or expression>` gives the `period`, `measure := <a number column or expression>` its sum as `total`; both are empty where not asked for. The column a period is taken from is listed too, each of its members in one period |
| `gloss.empty_texts()` | the texts that stand for no value in a file, for `nullstr` |

```sql read
FROM gloss.key_candidate('<source>.<table>');
FROM gloss.key_repeats('<source>.<table>', <key>);
FROM gloss.text_shape('<source>.<table>');
FROM gloss.slices('<source>.<table>');
FROM gloss.slices('<source>.<table>', per := <period>, measure := <measure>);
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

`part` is `''`, `_build`, `_checks`, `_rows` or `_gloss`. A comment on a schema goes into
`<schema>._gloss.schema_comment` (`comment`): the engine takes no `COMMENT ON SCHEMA`.
That table keeps every comment the schema ever had; the one that holds is the latest, and
`gloss.facts('<schema>')` shows only that one, with `object_name` `''`. Read a schema's
facts there. The reads that take a name read only that source or output; the name is
written out in the statement, it cannot come from a column of another read.

```sql read
FROM gloss.facts('<source>'); FROM gloss.facts('<output>') WHERE NOT decided AND NOT measured; FROM gloss.facts('<source>') WHERE problem IS NOT NULL;
FROM gloss.contract('<output>'); FROM gloss.odcs('<output>');
FROM gloss.checks('<output>'); FROM gloss.broken_views('<output>'); FROM gloss.unspecified('<output>');
FROM gloss.upstream('<output>', '<view>'); FROM gloss.downstream('<source>', '<table>');
FROM gloss.objects WHERE schema_name = '<source>'; FROM gloss.columns WHERE schema_name = '<source>' AND part = '' AND object_name = '<table>';
FROM gloss.column_lineage('<output>', '<view>'); FROM gloss.column_impact('<source>', '<table>', '<column>');
SELECT schema_name FROM gloss.schemas WHERE part = '' AND schema_name NOT IN ('gloss', 'main');
SELECT snapshot_id, snapshot_time, author, commit_message, changes FROM lake.snapshots();
```

## 8. What only a person knows

Do not guess what only a person knows. Write a question and go on with the rest. Where
it is which of two readings they mean, state the one you work with meanwhile: it shows
as assumed. Where it is a thing of theirs you do not have (a name, a definition, a
list of codes), there is nothing to assume: that part waits for their answer. The `ask` tool puts the open questions of one source or output
before the person: it takes the `schema`. It also shows them how its
contract stands, so that they can accept it.

```sql
INSERT INTO <source>._gloss.question (question_id, subjects, question, evidence)
VALUES ('<question id>', [['<source>', '<table>', '<column>']], '<the question, for a person>', '<what you saw in the data>');
```

A question carries what you propose, so the person answers by confirming or changing it, not by writing.

- **A view and its columns** (`proposal`): the view's name. The card shows the view as it stands with what is
  stated on it and on each column; its owner keeps, renames or leaves out each column, remarks on it and says what is
  missing. `subjects` lists everything put before them: the view and each column. A column they saw and left as it
  was is folded away when the view comes back: so state the same thing the same way in every view, and after a
  correction put a view back once.
- **A choice, a value, a yes or no** (`form`): a JSON Schema object. A choice is a string with `enum`, several
  choices an array whose `items` have `enum`, a yes or no a `boolean`, a value a `string` or `number`. Your reading
  is the field's `default`.

```sql
INSERT INTO <output>._gloss.question (question_id, subjects, question, proposal)
VALUES ('<question id> output', [['<output>', '<view>']], '<Is this the output you need?>', '<output>.<view>');
INSERT INTO <output>._gloss.question (question_id, subjects, question, evidence, form)
VALUES ('<question id> term', [['<output>', '<view>', '<column>']], '<Which reading is meant?>', '<what you saw, with counts>',
  '{"type": "object", "properties": {"reading": {"type": "string", "enum": ["<one>", "<other>"], "title": "<the term>", "default": "<one>"}}, "required": ["reading"]}');
```

In a decision, `answer` is what they chose, `value` holds the fields of the form or what they changed in the
output, `note` what they wrote beside it:

```sql read
SELECT question_id, q.subjects, q.question, d.answer, d.value, d.note
FROM <output>._gloss.decision d JOIN <output>._gloss.question q USING (question_id);
```

What is done about rows a rule or a check finds is such a choice: a `form` with the field `resolution` (`fixed at
source`, `expected`, `false positive`, `accepted`, `rows left out`, `value corrected`), the check in `subjects`. It
records the person's word and changes no state: the check stays red as long as it finds rows. Each check with what
was decided about it:

```sql read
SELECT c.object_name, c.rule, c.severity, c.sql, d.value->>'resolution' AS resolution, d.note
FROM gloss.checks('<output>') c
LEFT JOIN <output>._gloss.question q ON list_contains(q.subjects, [c.schema_name, c.part, c.object_name])
LEFT JOIN <output>._gloss.decision d USING (question_id);
```

A question is asked in the source or output it is about, and is decided there. What
concerns two of them is two questions, one in each: each has its own owner.

A person's answer is a row in `<source>._gloss.decision`. A fact that rests on it names
it: `"decision": "<question id>"`.

A question can come from anyone, not only from the agent that builds. Someone who reads
an output and doubts a figure raises the same kind of question, with the rows that
show it as its evidence and what it is about as its subjects. It ends in one of three
ways, and the decision says which: the reading was right, a term of the contract
changes, or the data was at fault.

Who cannot decide a question says so in a remark, and the question stays open for the
next person: "I do not know", "not mine, ask whoever keeps the source", a hint.
`gloss.open_questions('<source>')` shows the open questions of a source or output, each
with its `remarks` and who made them.

```sql
INSERT INTO <source>._gloss.remark VALUES ('<question id>', '<what you can say without deciding it>');
```

```sql read
FROM gloss.open_questions('<source>');
SELECT question_id, answer, note, value FROM <source>._gloss.decision;
```

## 9. Lineage, column by column

### Where a figure comes from: `gloss.column_lineage`

The question: which columns of which source tables is this output column made from,
and which columns decide whether a row is in the output at all?

```sql read
SELECT column_name, basis, in_schema, in_object, in_column, distance
FROM gloss.column_lineage('<output>', '<view>') WHERE basis <> 'not read' ORDER BY column_name, basis, distance;
```

One row is one place an output column ends at: a column of a table, or a view that makes the value itself:

- `basis` `value`: the column is in the expression that makes the output column,
  through every view between. That is wider than "is copied": a column a `CASE`
  tests is listed beside the one it returns. Several rows for one output column mean
  an expression over several columns, or the same figure taken from several systems.
  The lineage says which columns to look at; what is done with them is in the view's
  query (`duckdb_views()`, `sql`).
- `basis` `rows`, with `column_name` empty: the column is in no output value, and
  decides which rows the output has: a join, a filter or a group, of the output or of
  a view it reads. A wrong value there loses or doubles rows, and no figure looks wrong. `in_column` `*` is the table's
  rows themselves, whichever column: what a `count(*)` is made from.
- `in_object` a view and `in_column` empty: constants written into that view (rates,
  a code mapping). A source like any other, without a table: read it in the view's
  query, and ask who keeps it current. Or a build view that reads a file, where an
  output reads the build view and not its table: the column comes from the file.
- `distance`: 1 for a table the output names itself or through a macro, one more for each view and each filled table between.

For one figure, name the column: `WHERE column_name = '<column>'`. From the table on,
the load says the file.

**Is the lineage whole?** Rows with `basis` `not read` name a view on the way
(`in_object`) and a place in its query that is not followed to a table, in
`in_column`: `filter on f`, `join on d`, the name being the one the query uses there.
A table named in a string, `query_table('…')` or
`query('…')`, is such a place, and `gloss.downstream` of that table does not know the view. No such row: every source is listed. Otherwise read that place in the
view's query and add what it names by hand.

```sql read
SELECT DISTINCT in_schema, in_part, in_object, in_column AS place
FROM gloss.column_lineage('<output>', '<view>') WHERE basis = 'not read';
```

### What rests on a column: `gloss.column_impact`

The same graph from the other end. The question: if this column of a source table is
wrong, changes its meaning or goes, which output columns carry it, which views get
other rows, and which checks watch it?

```sql read
SELECT schema_name, part, object_name, column_name, basis, distance
FROM gloss.column_impact('<source>', '<table>', '<column>') WHERE basis <> 'not read' ORDER BY distance;
```

One row is one view, or one table a view fills, above the table: with `basis` `value` the column of it that is
made from yours; with `basis` `rows` and no column, a view whose rows yours decides,
and with it everything that view feeds. `part` `_checks` are checks, `part` `_rows` row views:
those rows say what watches the column. No row for an output means it does not
depend on the column, as far as the lineage is whole: a row with `basis` `not read`
names, once, a view above the table that has a place not followed to a table. Whether
that view depends on your column is in its query; the row is about the view, and is
the same for every column of the table. The same read answers for a column of a view
of constants: what is made from this rate.

The checks that watch it, and the facts stated on what is made from it:

```sql read
SELECT DISTINCT c.object_name, c.rule, c.severity, i.basis
FROM gloss.checks('<output>') c JOIN gloss.column_impact('<source>', '<table>', '<column>') i
  ON (i.schema_name, i.part, i.object_name) = (c.schema_name, c.part, c.object_name) WHERE i.basis <> 'not read';
SELECT f.object_name, f.column_name, f.property, f.value, f.decided, f.measured
FROM gloss.facts('<output>') f JOIN gloss.column_impact('<source>', '<table>', '<column>') i
  ON (i.schema_name, i.part, i.object_name, i.column_name) = (f.schema_name, f.part, f.object_name, f.column_name)
WHERE i.basis = 'value';
```

That a check reads the column does not mean it would notice a change to it. What a
check tests is its view's query; `sql` of `gloss.checks` only counts the rows it finds:

```sql read
SELECT view_name, sql FROM duckdb_views() WHERE schema_name = '_checks' AND view_name = '<check>';
```

A table, view or column the lake does not have is an error that names it. No row
therefore means what it says: nothing above the table carries the column.

What a view does with a column is in its query: read it. A number or a
condition written there and stated nowhere is a rule nobody stated; say
so.
