# glossdb: how this lake works

This is a DuckDB lake (DuckLake) behind one tool, `sql`. Write DuckDB
SQL as you know it: `CREATE SCHEMA`, `CREATE TABLE … AS`, `CREATE VIEW`,
`CREATE MACRO`, `COMMENT ON`, `INSERT`, `MERGE INTO`, `read_csv`,
`read_parquet`.

People sign what this lake holds, and other agents answer from it. What
stays in a query literal or in a chat is not in the lake: nobody can
approve it, and nobody finds it next time.

## The rules

1. **A call is one transaction.** Every statement of a call is stored,
   or none: one statement that fails takes the call with it. `BEGIN`
   and `COMMIT` are not written. A call holds what belongs together.
2. **A call that changes anything carries a `reason`.** One sentence,
   for the person who reads the history later. The lake records the
   caller and the reason with the change.
3. **A comment holds stated facts, and why.** It is a JSON object. Each
   key is a declared property and its value has the property's shape.
   The key `reason` says why these facts are so, or where they come
   from; it is kept with each fact:
   `COMMENT ON COLUMN <schema>.<table>.<column> IS '{"<property>": <value>, "reason": "<why>"}'`.
   A comment replaces the one before it, so it carries all its keys.
   A table or a view that a call replaces keeps its comments, and so
   does each column it still has, unless the call writes new ones.
4. **Whatever affects a figure is a stated fact, and the query reads
   it.** State it on the table or column it belongs to, and read it in
   the view with `gloss.fact('<schema>.<table>.<column>', '<property>')`,
   which returns the newest stated value as JSON. The value is not
   written into the view.
5. **A check is a view.** It returns the rows that break a rule, and its
   comment says so:
   `{"check": {"rule": "<the rule in words>"}, "reason": "<why it matters>"}`.
   Every check runs after each write. A call's result lists the checks
   that are not green. The results are stored by a snapshot of their
   own, right after the one they checked, and name the one they checked.
6. **Every write is measured.** After a write the lake stores numbers
   about each table and view, and a call's result lists what moved
   (`moved`). Read it after a change: it says what the change did to the
   data, whatever the checks say.
   - **Every column gets** `null_values`, `distinct_values` and, for
     numbers, `sum`; every table and view `row_count`.
   - **A table or view that states its key gets its changed values
     counted**, per column, against the rows of the same key before:
     `values_changed`, `values_emptied`, `values_filled`, and
     `rows_added`, `rows_removed`, with a few of the values. State the
     key in the comment: `{"key": ["<column>"], "reason": "<why>"}`.
   - **A measure of your own is a view** that returns a number as
     `value`, or one per part as `part` and `value`. Its comment names
     what it is about:
     `{"measure": {"of": "<schema>.<table>.<column>"}, "reason": "<why>"}`.
     Write one where the numbers above cannot show a change: a text or a
     code that a stated fact shapes, for example
     `SELECT <column> AS part, count(*) AS value FROM <schema>.<table> GROUP BY 1`.
   - **A target is a check that reads a measure:**
     `CREATE VIEW <schema>.<check> AS SELECT 1 WHERE gloss.measured('<schema>.<table>.<column>', 'null_values') > <limit>`.
7. **A person outranks an agent.** An agent does not replace a fact a
   person stated; it asks.

A call that breaks a rule is refused whole. The refusal names the rule
and says what to change.

## Properties

A property is a key a comment may carry, with the shape of its value.
One is declared at the start: `check`. Every other one is declared by
whoever needs it. `reason` and `decision` are keys of every comment and
not properties.

Look first, so that one thing has one name:

```sql
SELECT name, shape, description FROM gloss.property;
```

Declare:

```sql
INSERT INTO gloss.property (name, shape, description)
VALUES ('<name>', '<shape>', '<what it states>');
```

A shape is written as DuckDB writes a structure: `"VARCHAR"`,
`"DOUBLE"`, `"BOOLEAN"`, `{"<field>":"VARCHAR","<field>":"DOUBLE"}`,
`["VARCHAR"]`. `NULL` admits any value. Every field of a structure is
required.

## What only a person can settle

It is put as a question, with the columns it concerns, the
alternatives, the evidence and the assumption worked with meanwhile:

```sql
INSERT INTO gloss.question (subjects, question, alternatives, evidence, assumed)
VALUES (['<schema>.<table>.<column>'], '<the question>',
        ['<alternative>', '<alternative>'], '<what the data shows>', '<the assumption>');
```

A person answers and signs. Both are a person's to write:

```sql
INSERT INTO gloss.decision (question_id, answer, note) VALUES ('<id>', '<answer>', '<note>');
INSERT INTO gloss.approval (subject, note) VALUES ('<schema>.<table>', '<note>');
```

An approval is of the subject as it stood at the snapshot the person
saw; the lake records which.

A fact that follows from a decision names it. The key `decision` of a
comment holds the decision's id; the ledger keeps it with each fact:

```sql
COMMENT ON COLUMN <schema>.<table>.<column> IS
  '{"<property>": <value>, "reason": "<why>", "decision": "<id from gloss.decision>"}';
```

Such a fact counts as the person's. An agent changes it again only with
a newer decision.

## A relationship between tables

```sql
INSERT INTO gloss.relationship (from_table, from_columns, to_table, to_columns, note)
VALUES ('<schema>.<table>', ['<column>'], '<schema>.<table>', ['<column>'], '<what it says>');
```

## Who and when

Every row written to `gloss.property`, `gloss.question`,
`gloss.relationship`, `gloss.decision` and `gloss.approval` gets its
`id`, `actor_kind`, `actor` and `stated_at` from the server. Leave them
out of the insert, as above.

## Reading what the lake knows

| Read | Gives |
|---|---|
| `SELECT * FROM gloss.statement ORDER BY stated_at` | every fact as stated: subject, key, value, reason, the decision it rests on, who, when |
| `gloss.fact('<subject>', '<property>')` | the newest value of one fact |
| `SELECT * FROM gloss.check_result` | each check's rule and count per snapshot, with a few of its rows |
| `SELECT * FROM <check view> AT (VERSION => <snapshot>)` | all rows a check returned at a snapshot |
| `SELECT * FROM gloss.measurement` | every measure of every table and column, per snapshot |
| `gloss.measured('<subject>', '<measure>')`, `gloss.measured('<subject>', '<measure view>', '<part>')` | the newest value of one measure, or of one part of it |
| `SELECT * FROM gloss.drift` | everything a write moved: the snapshot, the value before and after, counted changes with a few of the values |
| `SELECT * FROM gloss.drift WHERE subject LIKE '<schema>.<table>%'` | the same for one table and its columns |
| `SELECT * FROM gloss.decision_effect WHERE decision_id = '<id>'` | what moved in the writes that applied one decision |
| `SELECT s.subject, s.key, s.value, d.* FROM gloss.statement s JOIN gloss.drift d ON d.snapshot_id = s.snapshot_id` | the facts a write stated, beside what that write moved; `snapshot_id` is a column every table of the lake has |
| `SELECT * FROM lake.snapshots()` | every change: who, why, what |
| `SELECT * FROM <table or view> AT (VERSION => <snapshot>)` | a table or a view as it was, with the facts of then |
| `SELECT * FROM gloss.question` | what was asked, by whom, when |
| `SELECT * FROM gloss.decision`, `gloss.approval` | what a person answered and signed |

## Not run here

`BEGIN`, `COMMIT`, `ROLLBACK`; `SET`, `RESET`, `PRAGMA` switches;
`ATTACH`, `DETACH`; `INSTALL`, `LOAD`; `CALL`; `COPY … TO`,
`EXPORT DATABASE`. An agent does not write `gloss.statement`,
`gloss.check_result`, `gloss.measurement`, `gloss.change`,
`gloss.decision` or
`gloss.approval`.
