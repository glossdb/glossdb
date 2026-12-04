# glossdb: how this lake works

This is a DuckDB lake (DuckLake) behind one tool, `sql`. Write DuckDB
SQL as you know it: `CREATE SCHEMA`, `CREATE TABLE … AS`, `CREATE VIEW`,
`CREATE MACRO`, `COMMENT ON`, `INSERT`, `UPDATE`, `DELETE`. A file is
read by a load (below), not by a query.

People sign what this lake holds, and other agents answer from it. What
stays in a query literal or in a chat is not in the lake: nobody can
approve it, and nobody finds it next time.

## How the lake is laid out

A top-level schema is a source or a contract. Each is laid out the
same way:

```
erp_east                       a source: what is delivered
erp_east.store_sales             a table as delivered
erp_east._build.store_sales      the load that fills it; looking around
erp_east._checks.month_missing   a check on the delivery

retail                         a contract: what is handed on
retail.sales                     an output
retail._build.sales_all          a step towards the outputs
retail._checks.sales_key_unique  a check on an output

gloss                          the server's own: the ledger and its reads
gloss._checks                    the checks every lake starts with
```

- **A schema holds its tables, and two parts beside them:** `_build`
  for its steps, `_checks` for its checks. Create the parts with the
  schema: `CREATE SCHEMA retail; CREATE SCHEMA retail._build; CREATE
  SCHEMA retail._checks;`.
- **A step lives in `_build`:** every view that fills a table or loads
  a file. The table it fills lies in the same schema: `retail.sales`
  where the schema's readers get it, `retail._build.<table>` where only
  later steps read it.
- **A check lives in `_checks`.**
- **A source's schema bears the source's name**, and its loaded tables
  lie directly in it, as delivered.
- **A name is written whole.** After `USE retail`, `sales` is found;
  a part is not: write `retail._build.sales_all`.
- **Build a contract from the sources.** A contract that reads another
  depends on its owner too.
- Nothing lies deeper than a part, no table is named `_build` or
  `_checks`, and `gloss` is the server's. The lake refuses what breaks
  the layout and says where the thing belongs.

## The rules

1. **A call is one transaction and one snapshot.** Every statement of a
   call is stored, or none: one statement that fails takes the call
   with it. `BEGIN` and `COMMIT` are not written. A call holds what
   belongs together. What a call states is recorded when its
   statements have run. Its measures and the results of its checks are
   taken right after the commit and stored in a snapshot of the
   server's own that follows it; each names the call's snapshot in
   `snapshot_id`. They are in the call's result and in the reads of
   `gloss` from the next call on. A check or a measure that fails is
   stored with its error and costs the call nothing. Where they could
   not be stored at all, the call's result says so in `not_measured`:
   the write itself is stored. A read of `gloss` in the same call
   shows the lake as it was before.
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
   written into the view. The lake then knows which columns the fact is
   in (`gloss.lineage`), and brings up to date what reads it when it
   changes.
5. **A view's comment says what the server keeps of its result.** One
   of three, and the server keeps it up to date in every call that
   changes something the view reads: a table, a column or a stated
   fact.
   - **A table**, on a view in `<schema>._build`:
     `{"table": "<schema>.<table>", "key": ["<column>"], "reason": "<why>"}`.
     The server creates the table with the view's rows and keeps it
     equal to them: rows deleted, values updated, rows inserted,
     matched on `key`. Without `key` the table is written whole when
     its rows differ. Read the table, not the view: it has a history,
     and a call's result says what changed in it. Only the server
     writes it; change the view and the table follows. Make a table
     this way for every output and for every step worth looking at. A
     view without such a comment is computed on every read.
   - **A check**: `{"check": {"rule": "<the rule in words>", "severity": "major"}, "reason": "<why it matters>"}`.
     The view returns the rows that break the rule. `severity` says
     how much a broken row matters to those who read the data:
     `minor`, `major` or `critical`; state `major` where you have no
     reason for another. The count and a few of the rows are stored; a
     call's result lists the checks it ran that are not green, each
     with its severity and a few of its rows. A check written in the
     lake is tested by nobody: its rule may be wrong, or the view may
     not find what the rule says. The result marks it `untested`, and
     so does `gloss.check_state`; the lake's own checks are tested with
     the server. A call runs the checks that read what it changed, so
     its list is not the state of the lake: `checks_in_lake` in the
     same result counts all checks, those that are not green and those
     that are green and tested by nobody. A check may read what the lake holds
     (`duckdb_columns()`, `duckdb_tables()`): it then runs in every
     call that creates, changes or drops a table or a view.
   - **A measure**: `{"measure": {"of": "<schema>.<table>.<column>"}, "reason": "<why>"}`.
     The view returns a number as `value`, or one per part as `part`
     and `value`. Write one where the numbers below cannot show a
     change: a text or a code that a stated fact shapes, for example
     `SELECT <column> AS part, count(*) AS value FROM <schema>.<table> GROUP BY 1`.
6. **A call's result says what it did to the data.** Read it after a
   change, whatever the checks say.
   - `changed`: per table, the rows the snapshot inserted, deleted and
     updated, and per column the values that changed.
   - `kept_tables`: the tables the server created or changed while
     bringing them up to date; `kept_tables_unchanged` counts those it
     compared and found equal.
   - `moved`: the measures that differ from the time before. Every
     table that changed, and every plain view that reads one, gets
     `row_count` and per column `null_values`, `distinct_values` and,
     for numbers, `sum`, `min` and `max`. A stated relationship adds
     `orphan_rows` and stated allowed values add `values_not_allowed`.
     The answer lists the forty that moved
     furthest; `moved_count` says how many moved, and `moved_all` is
     the read that returns them all.
   - **A target is a check that reads a measure:**
     `CREATE VIEW <schema>._checks.<check> AS SELECT 1 WHERE gloss.measured('<schema>.<table>.<column>', 'null_values') > <limit>`.
7. **A person outranks an agent.** An agent does not replace a fact a
   person stated; it asks.

A call that breaks a rule is refused whole. The refusal names the rule
and says what to change. A kept table always equals its view: a call
after which a kept table's view no longer runs, or returns two rows
with the same key, is refused.

## Loading a file

A file is read by a load: a view over the file whose rows the server
keeps in a table. Queries read the table. So the lake has a history of
what was loaded, and a load run again shows what the source changed.

```sql
INSERT INTO gloss.source (name, location, description)
VALUES ('<source>', '<directory or URL prefix>', '<what it is>');
CREATE SCHEMA <source>; CREATE SCHEMA <source>._build; CREATE SCHEMA <source>._checks;

CREATE VIEW <source>._build.<table> AS SELECT … FROM read_csv('<file under the location>');
COMMENT ON VIEW <source>._build.<table> IS
  '{"load": "<source>", "table": "<source>.<table>", "key": ["<column>"], "reason": "<why>"}';
```

A source is a schema of its name. The load is a view in the source's
`_build`, and its table lies directly in the source, under the name
the source gives it.

The view and its comment go in one call. The view selects, names and
types the columns, so that the table holds numbers as numbers and dates
as dates. Joining and every rule of the business come after, in the
steps of the contract that reads the table.
State the `key` where the file has one: a later load then updates the
rows that changed, deletes the rows the source no longer has, and the
call's result counts both.

**Typing a CSV file in the load.** A database or a Parquet file brings
its types; a CSV file does not, and is best delivered clean. Where it is
not, the load does three things:

```sql
CREATE MACRO <source>._build.read_day(x) AS
  coalesce(try_strptime(x, '%Y-%m-%d'), try_strptime(x, '%d/%m/%Y'))::DATE;
CREATE VIEW <source>._build.<table> AS
  SELECT <key>, <amount>, <source>._build.read_day(<day>) AS <day>
  FROM read_csv('<file>', nullstr = gloss.empty_texts(),
                types = {'<amount>': 'DOUBLE'}, store_rejects = true);
```

- `nullstr = gloss.empty_texts()`: a file writes "no value" in many ways
  (`N/A`, `-`, `#N/A`), and one such text makes a column of numbers a
  column of text. The lake's list reads them as empty, in every column
  of the file. So look first: `text_shape` counts per column the values
  that are on the list (`empty_texts`, with `NA` and blanks). Where one
  of them is a real code or part of a key, the source has its own list.
- `types` says what a column is. With `store_rejects = true` a line
  whose value does not fit is left out of the table. The call's result
  counts such lines for the table (`rejected_rows`) and shows a few
  (`rejected`), the count is a measure, and
  `gloss._checks.load_rejected_rows` is red while there are any (the
  measure is `rejected_rows` on the table).
  Without `store_rejects` such a line refuses the load.
- A date in more than one format is read by a function of the source,
  one format after the other. A value no format reads becomes empty;
  keep the delivered text beside it (`<day> AS <day>_text`) while that
  happens, and check it.

`SELECT * FROM gloss.text_shape('<source>.<table>')` says, per text
column of a loaded table, how many values read as a number or as a
date, and which do not. Read it after a first load with
`all_varchar = true`, which keeps every value as delivered: a key such
as `000100234` or `0001` keeps its zeros only as text, so type it
`VARCHAR`. Other options of the reader a file may need: `skip = <n>`
for title lines above the header, `decimal_separator = ','`, and
`filename = true` where one load reads many files (`'<dir>/orders_*.csv'`)
and the month is in the file's name.

A load is retired by dropping its view and its table in one call; the
table does not go with the view. A column that changes its type is listed under `retyped` in the
call's result, with the values that differ once read in the new type.

A file is named by its whole path: the source's location and what
follows it. To see which files a source holds, load their names the
same way, with `glob('<location>/**')` in place of the reader; a load
of `read_text('<file>')` brings a text file such as a description of
the data.

The file is read again when a call asks for it:

```sql
INSERT INTO gloss.load (query, note) VALUES ('<source>._build.<table>', '<why now>');
```

Every row of `gloss.load` is a load that was run, with who and when.

## Properties

A property is a key a comment may carry, with the shape of its value.
Five are declared at the start because the server reads them (`table`,
`key`, `load`, `check`, `measure`), and with them the terms of a data
contract (below). Every other one is declared by whoever needs it. `reason` and `decision` are keys of every comment and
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

It is put as a question, with the columns it concerns, what the data
shows, and a form: the fields a person settles, described as MCP
describes the form of an elicitation. A field's `default` is the
assumption worked with meanwhile.

```sql
INSERT INTO gloss.question (subjects, question, evidence, form)
VALUES (['<schema>.<table>.<column>'], '<the question>', '<what the data shows>',
        '{"properties": {
            "<field>": {"type": "string", "title": "<what it is called>",
                        "enum": ["<choice>", "<choice>"], "default": "<assumed>"},
            "<field>": {"type": "string"},
            "<field>": {"type": "integer", "minimum": 1}},
          "required": ["<field>"]}');
```

A field is a `string`, `number`, `integer` or `boolean`; a choice is a
string with `enum`, several choices an `array` whose `items` have
`enum`. A question with one choice, or one `boolean` for a yes/no, is
answered with one click. One without a form is answered in the person's
own words.

A table and its columns are put before a person as a proposal, not as
a form: the question names the declared table, and the card shows each
column with its type and what is stated about it. The person keeps,
leaves out, renames or remarks on each column and says what is
missing. Such a decision agrees the terms of the table and of its
columns. A column they saw before and left as it was, in this table or
in another that states the same about a column of that name, is folded
away.

```sql
INSERT INTO gloss.question (subjects, question, proposal)
VALUES (['<schema>.<table>'], '<the question>', '<schema>.<table>');
```

The tool `ask` puts the open questions before the person, as a card
in the conversation; they answer there. An answer is `confirmed` (as
assumed, nothing added), `corrected` (an assumption changed),
`answered` (nothing assumed was changed, and the person said more) or
`unknown`. `value` holds the fields as JSON, or for a proposal what the
person changed (`drop`, `rename`, `notes`, `missing`); `note` what they
wrote beside that, or in place of it where nothing fitted.

A person answers and signs. Both are a person's to write:

```sql
INSERT INTO gloss.decision (question_id, answer, note) VALUES ('<id>', '<answer>', '<note>');
INSERT INTO gloss.approval (subject, note) VALUES ('<schema>.<table>', '<note>');
```

An approval is of the subject as it stood at the snapshot the person
saw; the lake records which.

A fact that follows from a decision names it. The key `decision` of a
comment holds the decision's id, one id as text; the ledger keeps it
with each fact, in the column `decision_id` of `gloss.statement`:

```sql
COMMENT ON COLUMN <schema>.<table>.<column> IS
  '{"<property>": <value>, "reason": "<why>", "decision": "<id from gloss.decision>"}';
```

Where the facts of one comment rest on different decisions, `decision`
is an object with one id per property: `"decision": {"<property>": "<id>"}`.
A property it does not name rests on none.

Such a fact counts as the person's. An agent changes it again only with
a newer decision.

## What a fact rests on

`gloss.fact_now` lists every stated fact as it stands, a relationship
among them, with its `basis`:

- `decided`: a person stated it, or it rests on a person's decision on
  a question that names its subject in `subjects`.
- `measured`: the lake watches it. A required column, allowed values,
  a minimum, a maximum, a pattern, a row count and a relationship have
  a check of the lake's own; a key is held at every write. `holds`
  says whether the data meets it now.
- `assumed`: an agent stated it and nothing watches it: a unit, a
  tolerance, a meaning.

Nobody states a basis; it follows from who stated the fact and from
what watches it. The facts that tell the server what to do with a view
(`table`, `load`, `check`, `measure`) say nothing about the data and
are not listed.

`gloss.assumption` lists the assumed facts with what depends on each:
`output_columns`, the columns of outputs the fact flows into;
`checks`, the checks that read one of them; and `asked`, whether a
question names its subject in `subjects`, or put its table before a
person column by column (`proposal`). It is the rule of a decision: a
question on a table alone says nothing about its columns.

## A relationship between tables

```sql
INSERT INTO gloss.relationship (from_table, from_columns, to_table, to_columns, note)
VALUES ('<schema>.<table>', ['<column>'], '<schema>.<table>', ['<column>'], '<what it says>');
```

A name in such a row, here and in a question's `subjects` and
`proposal`, is written as a statement writes it: in any case, a part
that holds a dot in double quotes. The row is stored under the name the
lake holds, and a text that does not read as a name is refused
(`not_a_name`).

A relationship that follows from a decision names it in `decision_id`,
as a comment does under `decision`. It then counts as the person's: an
agent replaces it only with a newer decision.

A stated relationship is checked. After every write that changes one of
its tables the lake counts the rows whose columns are filled and find
no row on the other side (`orphan_rows`), and
`gloss._checks.relationship_orphans` lists the relationships where
there are any. The newest row for the same columns of the same table
holds; one that names no other table withdraws the relationship.

## Who and when

Every row written to `gloss.property`, `gloss.source`, `gloss.load`,
`gloss.schema_comment`, `gloss.question`, `gloss.relationship`, `gloss.decision` and
`gloss.approval` gets its `id`, `actor_kind`, `actor` and `stated_at`
from the server. Leave them out of the insert, as above.

## Reading what the lake knows

Start from lineage when the question is about a table's values. It
holds, for every column, the columns and the stated facts in it,
followed through every view and macro between; the list of facts alone
does not say which values a fact reaches. Every assumption in a table,
with who stated it, why, and whether a person decided it:

```sql
SELECT l.subject AS column_read, s.subject AS stated_on, s.key, s.value, s.reason,
       s.actor_kind, s.actor, s.decision_id, s.stated_at
FROM gloss.lineage l
JOIN gloss.statement s ON s.subject = l.source AND s.key = l.source_key
WHERE l.source_kind = 'fact' AND l.subject LIKE '<schema>.<table>.%'
QUALIFY row_number() OVER (PARTITION BY l.subject, s.subject, s.key
                           ORDER BY s.stated_at DESC) = 1
ORDER BY 1, 2, 3;
```

A column that is missing from this read has no stated fact in it: what
shapes it is in its view's query alone. Before a fact is changed, the
third read of the table below says which columns the change reaches.

| Read | Gives |
|---|---|
| `SELECT * FROM gloss.statement ORDER BY stated_at` | every fact as stated: subject, key, value, reason, the decision it rests on, who, when |
| `gloss.fact('<subject>', '<property>')` | the newest value of one fact |
| `SELECT role, source_kind, source, source_key FROM gloss.lineage WHERE subject = '<schema>.<table>.<column>'` | what is in a column: the columns and the stated facts that flow into its value (`role` is `value`), through every view and macro between |
| `SELECT … FROM gloss.lineage WHERE subject = '<schema>.<table>'` | what decides a table's rows (`role` is `rows`), and for a kept table the view it holds (`source_kind` is `query`); for a view, the macros it calls (`macro`) and the files it reads (`file`) |
| `SELECT subject FROM gloss.lineage WHERE source_kind = 'fact' AND source = '<subject>' AND source_key = '<property>'` | every column a stated fact is in |
| `SELECT * FROM gloss.check_state` | each check as it stands: the rule, its severity, whether it is one of the lake's own or tested by nobody (`tested` is `built-in` or `untested`), the count and a few rows of its newest run. A check runs when something it reads changed, so its newest run holds for the lake as it is now |
| `SELECT * FROM gloss.check_result` | the history: every run of every check, those of dropped checks included |
| `SELECT * FROM <check view> AT (VERSION => <snapshot>)` | all rows a check returned at a snapshot |
| `SELECT * FROM gloss.measurement` | every measure each time it was taken |
| `gloss.measured('<subject>', '<measure>')`, `gloss.measured('<subject>', '<measure view>', '<part>')` | the newest value of one measure, or of one part of it |
| `SELECT * FROM gloss.drift` | every measure that moved: the snapshot, the value before and after |
| `SELECT * FROM gloss.drift WHERE subject LIKE '<schema>.<table>%'` | the same for one table and its columns |
| `SELECT * FROM ducklake_table_changes('lake', '<schema>', '<table>', <snapshot>, <snapshot>)` | every row a snapshot inserted, deleted or updated in a table, an updated row as it was and as it is |
| `SELECT * FROM gloss.decision_effect WHERE decision_id = '<id>'` | what moved in the writes that applied one decision |
| `SELECT s.subject, s.key, s.value, d.* FROM gloss.statement s JOIN gloss.drift d ON d.snapshot_id = s.snapshot_id` | the facts a write stated, beside what that write moved; `snapshot_id` is a column every table of the lake has |
| `SELECT * FROM lake.snapshots()` | every change: who, why, what |
| `SELECT * FROM <table or view> AT (VERSION => <snapshot>)` | a table or a view as it was, with the facts of then |
| `SELECT * FROM gloss.source`, `gloss.load` | where files come from, and every load that was run |
| `SELECT * FROM gloss.question` | what was asked, by whom, when |
| `SELECT * FROM gloss.decision`, `gloss.approval` | what a person answered and signed |

## A data contract

A contract says what the owner of an output gets. Here it is a schema
of the lake that states `purpose`: its name is the contract's name, and
every table in it is an output.

```sql
CREATE SCHEMA <contract>;
INSERT INTO gloss.schema_comment (schema_name, comment) VALUES ('<contract>',
  '{"purpose": "<what it is for>", "usage": "<who reads it, for what>",
    "limitations": "<what it does not cover>", "owner": "<who decides>",
    "sla": {"frequency": "<how often>", "latency": "<how old at most>"},
    "instructions": "<what an agent answering from it must know>",
    "constraints": ["<what an agent must not do with it>"], "reason": "<why>"}');
CREATE TABLE <contract>.<table> (<column> <type>, <column> <type>);
COMMENT ON TABLE <contract>.<table> IS
  '{"grain": "<what one row is>", "key": ["<column>"],
    "quality": [{"rule": "<a rule in words>", "dimension": "<dimension>", "severity": "<minor, major or critical>"}],
    "reason": "<why>"}';
COMMENT ON COLUMN <contract>.<table>.<column> IS
  '{"description": "<what it means>", "required": true, "unit": "<unit>",
    "allowed_values": ["<value>"], "minimum": <smallest value>, "maximum": <largest value>,
    "pattern": "<regular expression>", "reason": "<why>"}';
```

- **A schema's comment is a row.** The engine takes no comment on a
  schema, so it is written to `gloss.schema_comment`. It is a comment
  in every other respect: stated facts by key, with a reason; a row
  replaces the one before it.
- **A table is declared before it is built**, empty. A view whose
  comment names it under `table` fills it, as long as it is empty or
  already that view's.
- **A term is agreed when it rests on a decision** (`decision`) on a
  question that names the term's subject in `subjects`, or when a
  person stated it. A decision on a table agrees the table's terms, not
  those of its columns. From then on an agent changes the term only
  with a newer decision, and a view that no longer returns an agreed
  column, in name or type, is refused.
- `unit`, `allowed_values`, `required`, `minimum`, `maximum`,
  `pattern`, `row_count` and `quality` are stated where a column or a
  table has them. The lake checks these on any column that states
  them, in a contract or in a source:
  - `required` (`gloss._checks.required_empty`) and `allowed_values`
    (`gloss._checks.value_not_allowed`);
  - `minimum` and `maximum`, the smallest and the largest value a
    column may hold, a number or a date written as the column's type
    writes it (`gloss._checks.value_out_of_range`);
  - `pattern`, a regular expression every value matches somewhere:
    `^` and `$` tie it to the whole value
    (`gloss._checks.value_not_matching`).

  On a table, `"row_count": {"minimum": <rows>, "maximum": <rows>}`
  states the fewest and the most rows it may have, `null` for a side
  without a limit (`gloss._checks.row_count_outside`). An empty value
  breaks none of them; that is what `required` is for. In the ODCS
  document they are `logicalTypeOptions` of the column and a
  `rowCount` rule of the table.
  A check of your own reads a term like any fact
  (`gloss.fact('<contract>.<table>.<column>', 'unit')`).

| Read | Gives |
|---|---|
| `SELECT * FROM gloss.contract_item` | the terms a contract states: the property, whether it is stated on the contract, a table or a column, and whether a contract is open without it |
| `SELECT * FROM gloss.term` | every term as it stands, with the decision it rests on, whether it is agreed (its `basis` is `decided`) and, where the lake watches it, whether it holds |
| `SELECT * FROM gloss._checks.item_open` | a check: the terms a contract needs and does not state, or states without a person's word on a question that names them |
| `SELECT * FROM gloss._checks.table_not_built` | a check: the tables of a contract no view fills |
| `SELECT * FROM gloss.contract_state` | each contract as it stands, its facts side by side: its stated terms by what they rest on (`terms_decided`, `terms_measured`, `terms_assumed`: the three add up, and the last two are not agreed yet) and the terms it needs and does not state (`terms_missing`); how many watched terms do not hold; its checks, those not green by severity and those nobody tested; what is not green upstream, on the tables its own are built from (`upstream_checks_red`, `upstream_facts_not_holding`); the questions that wait and since when. Nothing is rolled into one figure: what the facts add up to is the owner's to say |
| `SELECT document FROM gloss.odcs WHERE contract = '<contract>'` | the contract as a document of the Open Data Contract Standard 3.2; its `status` is `draft` while a term is open |

## What the lake says about its own state

The schema `gloss` holds reads on the lake's own records: lineage,
stated facts, questions. They are up to date after every call, and the
result of a call names a check of `gloss._checks` under
`checks_not_green`. They are the server's and are not measured: what
they hold is read from them. A team's own checks live in the `_checks`
of its schemas.

| Read | Gives |
|---|---|
| `SELECT * FROM gloss.output` | the outputs: each table of a contract, and each kept table that is no load and that no kept table reads |
| `SELECT * FROM gloss._checks.output_without_contract` | a check: the outputs that are in no contract |
| `SELECT * FROM gloss.column_without_check` | the columns of an output that decide the rows of no check, themselves or through what they flow into |
| `SELECT * FROM gloss.fact_now` | every stated fact as it stands, with what it rests on (`decided`, `measured`, `assumed`) and whether a watched one holds |
| `SELECT * FROM gloss.assumption` | the facts an agent assumed, with the columns of outputs each flows into, the checks that read them, and whether a question is about it |
| `SELECT * FROM gloss.question_open` | the questions no person has answered |
| `SELECT * FROM gloss.load_not_read` | the loaded tables no query reads |
| `SELECT * FROM gloss.key_candidate` | the columns filled in every row with no value twice, as last measured |
| `SELECT * FROM gloss.relationship_now` | the relationships as they stand |
| `SELECT * FROM gloss._checks.relationship_orphans` | a check: the stated relationships with rows that find no row on the other side |
| `SELECT * FROM gloss._checks.load_rejected_rows` | a check: the loads whose reader left lines of the file out |
| `SELECT * FROM gloss._checks.required_empty` | a check: the columns stated as required that have empty values |
| `SELECT * FROM gloss._checks.value_not_allowed` | a check: the columns with stated allowed values that hold another, with the commonest of those values and their rows |
| `SELECT * FROM gloss._checks.value_out_of_range` | a check: the columns with a stated `minimum` or `maximum` that hold a value below or above it, one row per bound, with the rows outside and the commonest of those values |
| `SELECT * FROM gloss._checks.value_not_matching` | a check: the columns with a stated `pattern` that hold a value of another form, with the commonest of those values and their rows |
| `SELECT * FROM gloss._checks.row_count_outside` | a check: the tables with a stated `row_count` that have fewer or more rows |

The lake has functions for looking at a table. Each takes a table by
its name in quotes and a column by its name, several in brackets.

| Read | Gives |
|---|---|
| `gloss.empty_texts()` | the texts that stand for no value in a file, for `nullstr` |
| `SELECT * FROM gloss.text_shape('<schema>.<table>')` | per text column: how many values are on the list of empty texts, read as a number, as a number with a comma, or as a date by family of formats (a value may read in more than one), and as two different dates. Every other value is reduced to its shape, a digit to `9` and a run of letters to `A`: `other_commonest` holds up to five shapes with their count and an example, each covering at least a twentieth of those values, and `other_shapes` says how many shapes there are: free text has many and lists none. `commonest_value` is the column's most frequent value. The rows come in the table's column order |
| `SELECT * FROM gloss.key_repeats('<schema>.<table>', (<column>, <column>))` | the keys that occur more than once |
| `SELECT * FROM gloss.value_overlap('<schema>.<table>', <column>, '<schema>.<table>', <column>)` | how far two columns hold the same values: `a_values`, `b_values`, `shared_values`, `a_rows_outside`, and a few values of each side alone (`a_only`, `b_only`) |
| `SELECT * FROM gloss.orphans('<schema>.<table>', <column>, '<schema>.<table>', <column>)` | the keys of the first table the second does not hold, and in how many rows each occurs |

## Not run here

- `BEGIN`, `COMMIT`, `ROLLBACK`; `SET`, `RESET`, `PRAGMA`; `ATTACH`,
  `DETACH`; `INSTALL`, `LOAD`; `CALL`; `COPY`; `EXPORT`; `EXPLAIN`;
  `PREPARE`, `EXECUTE`. `USE <schema>` is run.
- A query or a statement that reads a file (`read_csv`, `read_parquet`,
  `read_json`, a file name in place of a table): a file is read by a
  load.
- A statement that writes outside the lake: a temporary table, another
  database.
- A write to the schema `gloss` or `gloss._checks` other than the
  inserts shown on this page. `gloss.decision` and `gloss.approval` are
  a person's.
- What breaks the layout: a table or view named `_build` or `_checks`,
  a schema deeper than a part, a check outside `_checks`, a step
  outside `_build`, a table filled from another schema's step, a load
  outside the schema of its source.
- A write to a table the server keeps for a view.

The engine is DuckDB 2.0. A lambda is written `lambda x: x + 1`; the
arrow form (`x -> x + 1`) is refused.
