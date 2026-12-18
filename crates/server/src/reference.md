# How it is written, and what comes back

Names in `<…>` are yours. What can be read is in `gloss.reads`, what a fact may say in `gloss.vocabulary`.

## A source and its loads

```sql
CREATE SCHEMA <source>; CREATE SCHEMA <source>._build; CREATE SCHEMA <source>._checks;
INSERT INTO <source>._gloss.schema_comment VALUES
  ($${"source": {"location": "<where the files come from>", "delivery": "full"}, "owner": "<owner>"}$$);
CREATE VIEW <source>._build.<table> AS FROM read_csv('<file>');
COMMENT ON VIEW <source>._build.<table> IS $${"table": ["<source>", "<table>"]}$$;
INSERT INTO <source>._gloss.load VALUES ('<a note on this delivery>');
```

A build view reads a file, a load fills the table from it. The last line alone takes the next delivery; replacing a build
view loads too. A column that is new in the file is added to the table. `_gloss` comes with the schema.

| `delivery` | A file holds | Rows already in the table |
|---|---|---|
| `full` | the whole table | the table becomes the file, row for row: no key is read, a row that differs went and came |
| `patch` | only new and changed rows | changed where the file has their key, the others kept; it cannot say that a row is gone |
| `append` | new rows, as in a log | never touched |

A patch needs the table's `key`, and a file that holds each key once. A delivery is taken whole: where the load of one table
is stopped (a value that does not convert, a patch that cannot be applied), no table of that source moves, and
`failed_after_call` names each. With `store_rejects = true` in the build view's reader a line that does not convert is left
out instead, and listed by `gloss.rejected`.

A key is a rule: the lake marks the rows that repeat it, and stops nothing. One of several columns is the fewest that say
together which thing a row is. Start with the column the thing is known by; `gloss.key_repeats` lists the values several rows
share; add the column that says why they are different things, or the identifier another table gives through a join, until
nothing repeats; then try without each. A measure that happens to differ is no key. A list of entries may have none.

## A fact

```sql
COMMENT ON TABLE <source>.<table> IS $${"description": "<what it is>", "grain": "<what one row is>", "key": ["<key>"], "role": "fact", "fact_type": "transaction"}$$;
COMMENT ON COLUMN <source>.<table>.<column> IS $${"description": "<what it means>", "role": "measure", "unit": "<unit>", "additivity": "additive", "required": true}$$;
```

A comment replaces the one before: state everything that holds. A fact holds by name and stays when a view is replaced. On
a schema it is a row in `<schema>._gloss.schema_comment`, the latest holds. `FROM gloss.contract('<schema>')` has every
fact as one term, with what it rests on, and the terms nobody stated yet.

`key` and the filters (`required`, `allowed_values`, `minimum`, `maximum`, `pattern`, `references`) are watched. The row view
`<schema>._rows.<table>` has every row with the rules it breaks in `breaks`. Such a row is marked and passes on. Where the
owner decided that it does not belong in an output, `"leave_out": ["minimum"]` beside the rule (`["key"]` on the table) puts
the rule into `left_out`, and the output reads the row view:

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

## A check

```sql
CREATE VIEW <source>._checks.<check> AS SELECT <key> FROM <source>.<table> WHERE <column> IS NULL;
COMMENT ON VIEW <source>._checks.<check> IS $${"check": {"rule": "<the rule in words>", "severity": "major", "dimension": "completeness"}}$$;
```

Every view in `_checks` is a check: its rows are what is wrong. One rule on one table, so that each is red by itself and
names the table whose owner has to act. `dimension`: `uniqueness`, `completeness`, `conformity`, `consistency`, `accuracy`,
`timeliness` or `coverage`.

## A question, its answer, a remark

```sql
INSERT INTO <source>._gloss.question (question_id, subjects, question, evidence, form)
VALUES ('<question id>', [['<source>', '<table>', '<column>', '<property>']], '<the question, for a person>', '<what you saw, with counts>',
  $${"properties": {"reading": {"type": "string", "title": "<the term>", "enum": ["<one>", "<other>"], "default": "<one>"}}, "required": ["reading"]}$$);
INSERT INTO <output>._gloss.question (question_id, subjects, question, proposal)
VALUES ('<question id> output', [['<output>', '<view>'], ['<output>', '<view>', '<column>']], '<Is this the output you need?>', '<output>.<view>');
INSERT INTO <source>._gloss.remark VALUES ('<question id>', '<what you can say without deciding it>');
```

- `subjects`: what it is about, one or several. A table or view, a column, or one term: the property after the column,
  and `''` for the column where the term is the table's or view's (`['<output>', '<view>', '', 'grain']`). The person's
  answer decides the terms it names, and no others; a term that is asked again is open until that question is answered. An
  answer to a `proposal` decides which columns there are and their names.
- `form`: the fields the person settles, `string`, `number`, `integer`, `boolean`, a choice (`enum`) or several (`array` of
  `enum`). `default` is your reading.
- `proposal`: a view or table. The card shows it column by column with what is stated; the person keeps, leaves out, renames
  or remarks on each.
- Neither: the person answers in their own words. A remark or "I do not know" is always possible and needs no field.

What concerns two schemas is two questions, each has its owner. The answer is a row in `<schema>._gloss.decision`:
`answer`, `value` (the form's fields, or for a proposal `drop`, `rename`, `notes`, `missing`) and `note`.

What is done about the rows a check finds is a `form` with the field `resolution` (`fixed at source`, `expected`, `false
positive`, `accepted`, `rows left out`, `value corrected`) and the check in `subjects`. The check stays red while it finds rows.

## What a call answers

`read`: `{results}`, the rows of each statement. `write`:

| Field | Holds |
|---|---|
| `snapshot_id` | the state this call left. Any table, view or check as of it: `FROM <schema>.<name> AT (VERSION => <snapshot_id>)` |
| `rows_changed` | per statement the rows it changed |
| `state_after_call` | how what the call touched stands now: |
| `.load_changed` | per table that was filled, the rows that came, went and changed (a `full` delivery: came and went), the lines left out, and in `read` the statement that sets what came against what stood |
| `.tables` | each table whose rows changed and each view above it, read to the end |
| `.checks` | the rows each check finds, of those that read what changed |
| `.filters_broken` | per rule the rows that break it. A table with rules and no entry holds them all |
| `.facts_not_understood` | a property or a value `gloss.vocabulary` does not know: nothing watches it. A question's subject that names nothing: its answer decides nothing |
| `.views_broken` | each view the engine no longer accepts |
| `failed_after_call` | a load that was stopped or had nothing to read: the table stands as before. The call itself is stored |

A failed call: `{code, engine_error_kind, message, statement_number}`, nothing is stored. `statement`: change it. `busy`:
send it again. `deadline`: make it smaller. `internal`: report it. Without a `code` the call is stored: do not send it again.
