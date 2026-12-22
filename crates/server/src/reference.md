# glossdb reference: the SQL for each object and the format of each result

Names in `<…>` are placeholders. `gloss.reads` lists the views and macros of the lake. `gloss.vocabulary` lists the
metadata properties.

## A source and its loads

```sql
CREATE SCHEMA <source>; CREATE SCHEMA <source>._build; CREATE SCHEMA <source>._checks;
INSERT INTO <source>._gloss.schema_comment VALUES
  ($${"source": {"location": "<where the files come from>", "delivery": "full"}, "owner": "<owner>"}$$);
CREATE VIEW <source>._build.<table> AS FROM read_csv('<file>');
COMMENT ON VIEW <source>._build.<table> IS $${"table": ["<source>", "<table>"]}$$;
INSERT INTO <source>._gloss.load VALUES ('<a note on this delivery>');
```

A build view (`<source>._build.<table>`) reads a file. A load fills the table from its build view. To load the next
delivery, run the last line only. Replacing a build view also starts a load, except in a source with `append`
deliveries: there the next requested load reads through the new view. A column that is new in the file is added to
the table. A `full` delivery without a column that the table has fails, and the table is unchanged. The server creates `<source>._gloss` with the schema.

| `delivery` | A file contains | Effect on the rows already in the table |
|---|---|---|
| `full` | the whole table | The table is replaced by the file, row by row. No key is used: a row that differs is reported as one row removed and one row added |
| `patch` | only new and changed rows | A row whose key is in the file is updated; the other rows are kept. A patch cannot delete a row |
| `append` | new rows, as in a log | Existing rows are never changed |

A patch requires the table's `key` and a file that contains each key once. A delivery is loaded as a unit: if the load of
one table fails (a value that cannot be converted, a patch that cannot be applied), no table of the source changes, and
`failed_after_call` lists each table. With `store_rejects = true` in the reader of the build view, a line that cannot be
converted is skipped instead and listed by `gloss.rejected`.

A key is a rule: the lake reports the rows that repeat a key and blocks nothing. A composite key is the smallest set of
columns that identifies a row. Start with the identifier column. `gloss.key_repeats` lists the values that several rows
share. Add the column that distinguishes those rows, or an identifier from another table through a join, until no value
repeats. Then test whether the key still holds without each column. A measure whose values happen to differ is not a key.
A table of log entries may have no key.

## Metadata

```sql
COMMENT ON TABLE <source>.<table> IS $${"description": "<what it is>", "grain": "<what one row is>", "key": ["<key>"], "role": "fact", "fact_type": "transaction"}$$;
COMMENT ON COLUMN <source>.<table>.<column> IS $${"description": "<what it means>", "role": "measure", "unit": "<unit>", "additivity": "additive", "required": true}$$;
```

A comment replaces the previous comment: state every property each time. Metadata is looked up by object name, so it
survives `CREATE OR REPLACE VIEW`. For a schema, metadata is a row in `<schema>._gloss.schema_comment`; the latest row
applies.

`FROM gloss.contract('<schema>')` returns the contract: one row for the schema, then one per table and view, each
followed by its columns. A column has a row when a term is stated on it or a question names it.

| Column | Content |
|---|---|
| `part`, `object_name`, `column_name` | the table or view and the column. `part` is empty, `_build` or `_checks`. `column_name` is empty on the row of a table or view; both names are empty on the row of the schema |
| `type` | the type of a column |
| `columns_not_stated` | on the row of a table or view: its other columns, on which nothing is stated yet, as `{"<column>": "<type>"}` |
| `terms` | a JSON object with one entry per metadata property: `{"<property>": {"value": <value>, "basis": "<basis>"}}`. `basis` is `decided` (by a person), else `measured` (a rule, a key or a check validates it against table or delivery data), else `assumed` (by an agent). The value `null`: the term is not stated yet. On the row of the schema, `upstream` lists the schemas that its tables and views read; each has its own contract. `question_id`: the latest question about the term. `problem`: `gloss.vocabulary` does not define the property or the value |
| `questions` | a reference to each question about the row, open and answered: its `question_id`, the `property` where the question names a term, the view it shows to the owner (`proposal`), `asked_by` and, once it is answered, `answered_by`. `gloss.questions('<schema>')` has the text of each question, its evidence and the answer |
| `result` | on a table of a source its latest load, on a check its `rows_found` or DuckDB `error` and the `snapshot_id` read, or `{"pending":true}` until a delivery check runs |
| `snapshot_id` | the snapshot that recorded the terms of the row. `lake.snapshots()` has its author and reason |
| `changed_since` | whether the row changed after the owner accepted the contract |

```sql read
SELECT object_name, column_name, t.key AS property, t.value->>'value' AS value, t.value->>'basis' AS basis
FROM gloss.contract('<source>') c, json_each(c.terms) t;
SELECT object_name, column_name, type, terms->'unit'->>'value' AS unit FROM gloss.contract('<source>') WHERE part = '';
```

`key` and the rule properties (`required`, `allowed_values`, `minimum`, `maximum`, `pattern`, `references`) are validated.
The row view `<schema>._rows.<table>` returns every row with the rules it violates in the column `violations`. A violating row
is flagged and still flows into the outputs. If the owner decided that such rows do not belong in an output, add
`"leave_out": ["minimum"]` next to the rule (`["key"]` on the table). The rule then appears in the column `left_out`, and
the output reads the row view:

```sql read
SELECT <key>, <column> FROM <source>._rows.<table> WHERE len(left_out) = 0;
SELECT unnest(left_out) AS rule, count(*) AS rows FROM <source>._rows.<table> GROUP BY 1;
```

## An output

```sql
CREATE SCHEMA <output>; CREATE SCHEMA <output>._checks;
INSERT INTO <output>._gloss.schema_comment VALUES
  ($${"specification": "<what was asked for, as it was given, or the file that holds it>", "owner": "<owner>"}$$);
CREATE VIEW <output>.<view> AS SELECT <key>, <column> FROM <source>.<table>;
COMMENT ON VIEW <output>.<view> IS $${"grain": "<what one row is>", "key": ["<key>"]}$$;
```

## A data quality check

```sql
CREATE VIEW <source>._checks.<check> AS SELECT <key> FROM <source>.<table> WHERE <column> IS NULL;
COMMENT ON VIEW <source>._checks.<check> IS $${"check": {"rule": "<the rule in words>", "severity": "major", "dimension": "completeness"}}$$;
```

Every view in `_checks` is a check: it returns the rows that violate its rule. Write one check per rule and table, so that
each check fails on its own and identifies the table whose owner must act. `dimension`: `uniqueness`, `completeness`,
`conformity`, `consistency`, `accuracy`, `timeliness` or `coverage`.

The default scope is `table`. `gloss.checks('<schema>')` and `gloss.contract('<schema>')` report the result at
the current snapshot. The first read runs the check and the server caches the result for that snapshot.

For a check that reads a file, set `"scope":"delivery"` inside `check` on the source's check view. For example,
`{"check":{"scope":"delivery","rule":"Every line in the file has an order number"}}`. The server runs it after
a successful load of that schema, even when no table rows changed. Keep the files in place until the call returns.
Both reads report the saved count or error and the load's snapshot. A failed load leaves the previous result in
place. A new or replaced view or a new comment on it makes the result pending until the next successful load.

`FROM <schema>._checks.<check>` runs the view directly. Even with `AT (VERSION => n)`, a file is read as it is now.

## A question, its answer, a remark

```sql
INSERT INTO <source>._gloss.question (question_id, subjects, question, evidence, form)
VALUES ('<question id>', [['<source>', '<table>', '<column>', '<property>']], '<the question, for a person>', '<what you saw, with counts>',
  $${"properties": {"reading": {"type": "string", "title": "<the term>", "enum": ["<one>", "<other>"], "default": "<one>"}}, "required": ["reading"]}$$);
INSERT INTO <output>._gloss.question (question_id, subjects, question, proposal)
VALUES ('<question id> output', [['<output>', '<view>'], ['<output>', '<view>', '<column>']], '<Is this the output you need?>', '<output>.<view>');
INSERT INTO <source>._gloss.remark VALUES ('<question id>', '<what you can say without deciding it>');
```

- `subjects`: what the question is about, one or several entries. An entry is a table or view, a column, or one term: the
  property after the column, with `''` as the column for a term of the table or view
  (`['<output>', '<view>', '', 'grain']`). The owner's answer decides the terms that the question names, and no others. A
  term that is asked about again is open until the new question is answered. An answer to a `proposal` decides which
  columns the view has and their names.
- `form`: the fields the person fills in: `string`, `number`, `integer`, `boolean`, a single choice (`enum`) or a multiple
  choice (`array` of `enum`). `default` is your assumption.
- `proposal`: a view or table. The card shows it column by column with its metadata. The person keeps, drops, renames or
  comments on each column.
- Neither `form` nor `proposal`: the person answers in free text. A person can always add a remark or answer "I do not
  know".

A topic that concerns two schemas needs two questions, one for each owner. The answer is a row in
`<schema>._gloss.decision`: `answer`, `value` (the fields of the form, or for a proposal `drop`, `rename`, `notes`,
`missing`) and `note`.

To record how the rows found by a check are handled, ask a question with the check in `subjects` and a `form` with the
field `resolution` (`fixed at source`, `expected`, `false positive`, `accepted`, `rows left out`, `value corrected`). The
check keeps failing while it returns rows.

## The result of a call

A call without `reason` runs in a read-only transaction and returns `{results}`: the rows of each statement. A call with
`reason` may change the lake and returns:

| Field | Content |
|---|---|
| `snapshot_id` | the snapshot this call created. To read a table, view or check as of that snapshot: `FROM <schema>.<name> AT (VERSION => <snapshot_id>)` |
| `rows_changed` | per statement, the number of rows it changed |
| `state_after_call` | the current state of the objects the call affected: |
| `.load_changed` | per loaded table: the rows added, removed and changed, and in `columns_changed` the columns in which the changed rows differ. A row is changed when its key is the same before and after; without a stated `key`, a `full` delivery reports it as one row removed and one row added, the skipped lines, and in `query` a statement that compares the delivery with the previous snapshot |
| `.tables` | each table whose rows changed and each view that depends on it, with its row count |
| `.checks` | table checks affected by the write and checks of a loaded source, with the number of rows or the DuckDB error. Delivery checks appear only on a successful load |
| `.rules_violated` | per rule, the number of rows that violate it, and in `leaves_out` whether the rule is listed in `leave_out`. A table with rules and no entry has no violation |
| `.metadata_invalid` | a property or a value that `gloss.vocabulary` does not define: it is not validated. A question subject that matches no object: the answer to that question decides nothing |
| `.not_stated` | for each table and view the call created, replaced or commented on: the terms its contract does not state yet, with the `columns` that lack them. `gloss.contract` lists the same terms with the value `null` |
| `.views_broken` | each view that DuckDB can no longer bind |
| `failed_after_call` | a load that failed or found no file: the table is unchanged. The call itself is committed |

A failed call returns `{code, engine_error_kind, message, statement_number}` and commits nothing. `statement`: correct the
statement. `busy`: send the call again. `deadline`: reduce the work of the call. `internal`: report it. A result without
`code` is committed: do not send the call again.
