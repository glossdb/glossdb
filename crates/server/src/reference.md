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
   or none. `BEGIN` and `COMMIT` are not written.
2. **A call that changes anything carries a `reason`.** One sentence,
   for the person who reads the history later. The lake records the
   caller and the reason with the change.
3. **A comment holds stated facts.** It is a JSON object. Each key is a
   declared property, and its value has the property's shape:
   `COMMENT ON COLUMN <schema>.<table>.<column> IS '{"<property>": <value>}'`.
   A comment replaces the one before it, so it carries all its keys.
4. **Whatever affects a figure is a stated fact, and the query reads
   it.** State it on the table or column it belongs to, and read it in
   the view with `gloss.fact('<schema>.<table>.<column>', '<property>')`,
   which returns the newest stated value as JSON. The value is not
   written into the view.
5. **A check is a view.** It returns the rows that break a rule, and its
   comment says so: `{"check": {"rule": "<the rule in words>"}}`. Every
   check runs after each write. A call's result lists the checks that
   are not green.
6. **A person outranks an agent.** An agent does not replace a fact a
   person stated; it asks.

A call that breaks a rule is refused whole. The refusal names the rule
and says what to change.

## Properties

A property is a key a comment may carry, with the shape of its value.
One is declared at the start: `check`. Every other one is declared by
whoever needs it.

Look first, so that one thing has one name:

```sql
SELECT name, shape, description FROM gloss.property;
```

Declare:

```sql
INSERT INTO gloss.property VALUES ('<name>', '<shape>', '<what it states>');
```

A shape is written as DuckDB writes a structure: `"VARCHAR"`,
`"DOUBLE"`, `{"<field>":"VARCHAR","<field>":"DOUBLE"}`, `["VARCHAR"]`.
`NULL` admits any value. Every field of a structure is required.

## What only a person can settle

It is put as a question, with the columns it concerns, the
alternatives, the evidence and the assumption worked with meanwhile:

```sql
INSERT INTO gloss.question VALUES
  (uuid()::VARCHAR, ['<schema>.<table>.<column>'], '<the question>',
   ['<alternative>', '<alternative>'], '<what the data shows>', '<the assumption>');
```

A person answers in `gloss.decision` and signs in `gloss.approval`.
Both are a person's to write.

## A relationship between tables

```sql
INSERT INTO gloss.relationship VALUES
  (uuid()::VARCHAR, '<schema>.<table>', ['<column>'], '<schema>.<table>', ['<column>'], '<what it says>');
```

## Reading what the lake knows

| Read | Gives |
|---|---|
| `SELECT * FROM gloss.statement ORDER BY stated_at` | every fact as stated: subject, key, value, who, why, when |
| `gloss.fact('<subject>', '<property>')` | the newest value of one fact |
| `SELECT * FROM gloss.check_result` | each check's count, per snapshot |
| `SELECT * FROM lake.snapshots()` | every change: who, why, what |
| `SELECT * FROM <table or view> AT (VERSION => <snapshot>)` | a table or a view as it was, with the facts of then |
| `SELECT * FROM gloss.question` | what waits for a person |

## Not run here

`BEGIN`, `COMMIT`, `ROLLBACK`; `SET`, `RESET`, `PRAGMA` switches;
`ATTACH`, `DETACH`; `INSTALL`, `LOAD`; `CALL`; `COPY … TO`,
`EXPORT DATABASE`. An agent does not write `gloss.statement`,
`gloss.check_result`, `gloss.decision` or `gloss.approval`.
