# Architecture

Status: built, in `crates/`; section 6 says what is tested and what is
not. Measured on DuckDB 2.0.1 with DuckLake 1.1; "measured" below
means a test on that release, on the tables and views agents built in
five evaluation cases (157 objects).

glossdb is the data backend for agents whose work has to be auditable.
An agent writes the DuckDB SQL it knows. glossdb records who changed
what and why, keeps each assumption as a stated fact, knows which
facts and which source columns are in each value, and says after each
change what it did to the data.

## 1. Where the truth comes from

glossdb reads no meaning out of a statement's text. Each question has
one source, and it is the engine's or the lake's.

| Question | Source | Measured |
|---|---|---|
| What kind of statement is this? | the engine's parser: its statement type (`CALL`, `COPY`, `SET`, `ATTACH`, a transaction statement, …) | yes |
| What does it write? | the bound plan (`json_serialize_plan`): a typed target for `INSERT`, `UPDATE`, `DELETE`, `DROP`, `CREATE VIEW`, `COMMENT ON`, `ALTER`, `SET` | yes |
| Which table functions does it call? | the bound plan: every scan that is no scan of a lake table, by the function's name | yes; every table function of the release is classified, and a test fails when a release adds one |
| What does a query read, column by column, and which facts? | the bound plan: views and macros expanded to scans of lake tables; a fact read is a scan of the ledger filtered on its subject and property | 97 of 99 plans read, 840 column types equal to the catalog's, 25 of 25 fact reads named |
| Does a query read a file? | the parsed tree (`json_serialize_sql`): a table function node | yes |
| What did a commit change? | the lake's snapshot (`changes`) | yes |
| Which rows and values changed? | the lake's change feed (`table_changes`): inserts, deletes, and each update with the row before and after | 250,000 rows: 0.01 s |
| Who, and why? | the snapshot's author and message | yes |

Two limits, both measured:

- A plan that scans a file cannot be serialized (`read_csv`,
  `read_parquet`, `read_json`), and neither can any view built on such
  a view. Section 3 turns this into the rule for sources. The engine
  says which kind of failure it was (`error_type`), so a plan it could
  not write out is told apart from a statement it refuses.
- Planning binds the statement and runs nothing (measured: a planned
  option change and a planned expiry of snapshots changed nothing). It
  does read a file's header where the statement names one.
- A read-only transaction stops writes to the lake's tables, and does
  not stop a table function that changes the lake's options (measured).
  So a read is admitted by the same rules as a write.
- The change feed has no entry for a transaction that is still open.

The plan's JSON can change with a DuckDB release. Releases are rare
and the pin is ours: the plan is read in one crate, whose tests take
their plans from the pinned engine. An operator or
expression that crate does not know is an error, not a guess, and each
column reference is checked against the type of the column it lands on.

## 2. The data model

A **dataset** is a top-level schema of the lake: a source, which is
delivered, or a contract, which is handed on. The ledger is the schema
`gloss` and covers the whole lake.

**The layout.** Every top-level schema is laid out the same way, with
the engine's schemas inside schemas:

```
erp_east                       a source
erp_east.store_sales             a table as delivered
erp_east._build.store_sales      the load that fills it
erp_east._checks.month_missing   a check on the delivery
retail                         a contract
retail.sales                     an output
retail._build.sales_all          a step towards the outputs
retail._checks.sales_key_unique  a check on an output
gloss, gloss._checks           the ledger, the server's reads and its checks
```

- A schema holds its tables and two parts: `_build` for its steps,
  `_checks` for its checks. Nothing lies deeper. The two names are
  reserved, so a written name reads back by rule: `retail._build.x` is
  the object `x` in the part `_build` of `retail`.
- A view that fills a table or loads a file is a step and lives in a
  `_build`; the table lies in the same schema. A check lives in a
  `_checks`. A load lives in the schema that bears its source's name.
  The stage "admit" and the reading of kept queries refuse what breaks
  this, each with a code (`reserved_name`, `schema_layout`,
  `check_outside_checks`, `step_outside_build`, `table_outside_schema`,
  `load_outside_source`).
- A contract may read another contract's tables; lineage carries it. By
  convention a contract is built from the sources, so that it depends
  on no other owner. A dataset that several contracts share becomes a
  top-level schema of its own.
- The engine reports a schema by its last name alone. The views
  `gloss.catalog_schemas`, `_tables`, `_views` and `_columns` name it
  whole, and every catalog read of the server goes through them. A
  plan names an object with all its parts, so lineage needs no lookup.
  The parser reads `retail._build.x` as catalog `retail` before it
  looks anything up: nothing of the server reads a name before binding.

Later, without a change to the layout: terms on a source, which make it
a contract someone else owes.

A **subject** is what a fact, a measurement or a lineage edge is about:
a schema (a dataset or one of its parts), an object in it, or a column
of an object. In the code it is one type with three parts; the schema
part is `retail` or `retail._build`. The ledger's own tables store the parts
(`schema_name`, `object_name`, `column_name`) and beside them the
written form (`subject`, as in `'s.t.c'`), which is the name a query
reads a fact or a measure by. A part that holds a dot is written in
double quotes, so the written form reads back to the same parts.

| Thing | What it is | Stored as |
|---|---|---|
| Source | a place outside the lake: a name and a location | a row of the ledger (`gloss.source`) |
| Load | one reading of a source into its table, asked for by a caller | a row of the ledger (`gloss.load`) |
| Kept query | a query the lake keeps and the server runs: a view | the lake's view, versioned by the lake |
| Result | what a kept query returned at a snapshot | rows of a table, a count, or numbers (section 3) |
| Property | a key a fact may carry, with the shape of its value | a row of the ledger |
| Fact | a stated assumption on a subject, with who and why, and the decision it rests on | a JSON comment in the lake; every statement of it a row of the ledger |
| Question, decision, approval | what a person is asked, answers and signs | rows of the ledger |
| Lineage edge | a subject (an object or one of its columns), a source (a column, a fact, a table function, a file, a view the query names, a macro of the lake it calls), and whether the source flows into the value or decides the rows | rows of the ledger (`gloss.lineage`), written when a view is created or changed and when a statement fills a table |
| Measurement | one number about a subject, or a part of it | rows of the ledger |

Every row carries the snapshot that wrote it; the lake provides that
column (`snapshot_id`), so the ledger stores no snapshot number of its
own. A row of a transaction that is still open has none yet (measured:
it reads as NULL), so a read that wants the newest row puts those
first.

## 3. Kept queries and their results

One mechanism covers loading, building, checking and measuring: a view
is the kept query, its comment says what the server keeps of its
result, and the server stores that result.

| The view's comment carries | The query reads | The server keeps | Brought up to date |
|---|---|---|---|
| `table` and `load` | files under the location of the source `load` names | the rows, in the table `table` names | when a caller asks: a row written to `gloss.load` |
| `table` | lake tables | the rows, in the table `table` names | in the call that changed something it reads |
| `check` | lake tables | the count of rows, and a few of them | the same |
| `measure` | lake tables | the numbers it returns | the same |

**The view and its table are two objects.** DuckDB stores nothing for
a view: every read computes it again. The table is what the server
adds: the rows the view's query returned, kept up to date. Callers read
the table. A view without such a comment stays a plain view, computed
on every read. The view's comment names the table (`"table":
"<schema>.<table>"`). The table is created in the statement that
writes that comment, so the statements after it in the same call can
read it. Only the server writes it: a statement of a caller that
targets it is refused.

**Why a view and not `CREATE TABLE AS`.** The lake keeps a view's query
and versions it. Of `CREATE TABLE AS` it keeps the columns only
(measured), so the query that built the table would be gone. An agent
may still write `CREATE TABLE AS`; such a table has the lineage of that
one statement and is not brought up to date.

**Sources.** A file is read only by a `load`, under the location of a
declared source. Everything else reads lake tables. This is the usual
order of extract, load, transform. It is required here because a view
over a file has no history, changes without a write, and cannot be
planned.

**A result is a cache, and the lake says when it is out of date.**
Inside the lake a result depends on what its lineage names. It is
current until one of those changes, and the lake's snapshot says when
that happens. At the edge nobody watches the source, so a load is an
explicit, recorded act: a caller writes a row to `gloss.load`, and the
server reads the source again in that call. How old a load may be is a
target on a measure over `gloss.load`, the age of the newest load.

**A result table is brought up to date by comparison**, not replaced:
delete the rows the query no longer returns, update the rows whose
values differ, insert the new ones, matched on the table's stated
`key`. Without a key every row is deleted and inserted when the rows
differ, and the call's answer says so. Measured on 250,000 rows through
the server: a reload with 250 rows deleted, 494 values changed and 100
rows added took 0.18 s and reported exactly those; a reload that brings
nothing new changes no row of the table, so facts, measurements and
approvals stay bound to the same data. When the view's columns change,
the table's columns are added, dropped, or dropped and added for
another type, in the same transaction (measured), and the table stays
the same object. Two floating point values closer than one part in a
billion count as equal: a sum does not come out the same twice. A replaced table (`CREATE OR REPLACE`) is a new
object and loses its history. `MERGE INTO` on DuckLake takes one update
or delete action, so the comparison is three statements in the call's
transaction.

**A kept query that changes** stays the same object. The lake versions
the view, so the change is a snapshot with who and why, and no hash of
the query is kept beside it. What the change puts in question is read,
not stored: the facts and approvals stated on the changed columns
before that snapshot, and the results downstream of them. Rows can no
longer be matched when the key changes; the table is then deleted and
inserted whole.

**Drift.** After a commit the change feed holds every changed row of
every table, with the values before and after. Changed values per
column, rows a source deleted, and deletes in a period already closed
are reads of the feed; they are not stored a second time. A call's
answer reads it for the tables the call touched. A measurement that
differs from the one before it is drift as well (`gloss.drift`). Its
cause is read through lineage: of the facts a write restated, those
upstream of the column that moved.

**What is measured.** Every table a call changed, and every plain view
that reads something it changed: its rows, and per column the empty
values, the distinct values and, for numbers, the sum, the smallest
and the largest. A view whose comment carries `measure` adds numbers of
its author's own.

**What follows from a statement.** A relationship, a required column
and a list of allowed values are checked without a view per statement.
The server measures each one when a table it reads changed or when it
was stated (`orphan_rows` per relationship, `values_not_allowed` per
column; a required column reads `null_values`), and three checks of
`gloss._checks` read those measurements. So a lake with a thousand
relationships has one check, and stating a thing is all an agent does.
A load whose reader stores its rejects has the lines it left out
counted while its rows are read (`rejected_rows`, a fourth check reads
it), and a column that changes its type is reported with the values
that differ once read in the new type. Functions for looking at a table (`text_shape`, `key_repeats`,
`value_overlap`, `orphans`) and the list of texts that stand for no
value are macros of `gloss`, made with the ledger.

**A data contract.** A contract is a schema that states `purpose`. Its
tables are declared before they are built, and a kept view fills a
declared table while it is empty. Its terms are stated facts on the
schema, its tables and their columns, so each has its shape, its reason
and the decision it rests on; the engine takes no comment on a schema,
so a schema's comment is the newest row of `gloss.schema_comment`. A
new lake gets the properties of those terms and, in `gloss`, the reads
on them: the terms as they stand, what is open, what no view fills, and each
contract as an ODCS document. A column whose facts are a person's is
not dropped or retyped through an agent's view. Nothing else in the
server knows a contract.

**The lake's own state.** A new lake gets, in `gloss` and
`gloss._checks`, views over lineage, stated facts and questions that list what is open (the
outputs, the columns of an output no check covers, the facts an agent
stated and asked nobody about, the questions that wait, the loads
nothing reads). The server makes them in a call of its own, so they are
kept up to date like every view; nothing else in the server knows them.
Such a view is measured by its row count alone, so a call that moves
one names it. They are the server's, as all of `gloss` is; a team's own
checks live in the `_checks` of its schemas.

## 4. A call

A call whose statements are all queries runs beside the writes, in a
read-only transaction; it passes stages 1 to 3
and answers. Any other call is one transaction and adds one snapshot. Its stages:

1. **Analyse.** A statement of a kind the parser names as closed is
   refused before it is planned. Otherwise its bound plan is read: its
   kind, what it writes, the tables it scans, the table functions it
   calls. A statement whose plan the engine cannot write out is not
   run.
2. **Admit.** Rules over the analysed statement:
   - the engine's switches and the lake's maintenance are closed, as
     statements and as table functions;
   - a table function is one a query may call, a file reader, or
     closed, and a file reader is refused: a file is read by a load;
   - an operator the plan crate does not know is refused;
   - a statement writes the lake and nothing else;
   - the ledger's schema is the server's, its own tables are written
     by nobody else, a person's tables not by an agent;
   - a kept table is written by the server alone.
3. **Execute**, in the transaction. Statements are analysed, admitted
   and run one after the other, since a later one may read what an
   earlier one made.
4. **Derive.** Comments of a replaced object carried over. Facts from
   the comments the call changed. Lineage for every view the call
   created, every view whose comment changed, and every view that
   reads something the call reshaped; for a table a statement filled,
   the lineage of that statement.
5. **Validate**, on the state the call leaves: a comment's shape, a
   property and a source declared once, a person's word not replaced
   by an agent, a view kept one way, a view that reads a file a load
   under the location of its declared source.
6. **Bring up to date.** The kept tables that lineage names downstream
   of the call's changes, by comparison, in the order they read each
   other. A kept table whose query now fails, or returns two rows with
   one key, refuses the call and is named in the refusal: a stored
   table equals its query at its snapshot.
7. **Commit**, with the caller and the reason.
8. **Measure**, after the commit, on the call's connection and before
   the next write: the measures and the checks that lineage names
   downstream of the call's changes. Each is read by itself first, so
   one whose query fails ends nothing and is recorded as a finding.
   Then one transaction of the server's stores all results, each with
   the snapshot of the write in `snapshot_id`; the lake's snapshot of
   that transaction says whose results it holds. A read that depends
   on results stored here (a check on a measure) runs inside that
   transaction. A lake whose newest snapshot is a write without
   results, because the server was stopped between the two, is
   measured whole when it is opened.
9. **Answer.** The snapshot, the facts stated, the kept tables brought
   up to date, from the change feed what changed in each table, the
   checks run that are not green, the measures that moved.

## 5. Crates

| Crate | Owns | Depends on |
|---|---|---|
| `engine` | DuckDB and the lake: a connection per call, one write at a time, the deadline, the transaction, results, snapshots, the parser's statement type, the raw plan | DuckDB |
| `plan` | the bound plan and the parsed tree as Rust types: what a statement is, writes and reads; column lineage | nothing of ours |
| `core` | the data model as types, the ledger's schema, the server's reads on contracts and on the lake's own state, the stages of a call, one module each: `admit`, `facts`, `lineage`, `kept`, `results`, `call` | `engine`, `plan` |
| `server` | the interfaces, the caller's identity, the record of calls, the skills (`skills/`, compiled in; a folder named at start adds more) | `core` |

**Every call has a connection of its own**, made on one of the
runtime's blocking threads and closed when the call ends: an open
transaction or a temporary table does not outlive its call, and a fault
in one call does not stop the next. **Writes** run one at a time; a
bounded number wait, and a call that finds too many waiting is refused
at once. The ledger's rules need this: two transactions that insert
into the same table both commit (measured), so two calls that each
declare the same property would both pass their own check. **Reads**
run beside the writes, many at once. A call that classifies as a write
first passes through a read. **A call ends**: past the deadline it is
interrupted and stores nothing; a read whose caller has gone is
interrupted too, a write runs to its end. A commit that conflicts with
another process writing the lake is retried a bounded number of times;
repeated conflicts open a circuit breaker and writes are refused until
it closes. A new lake gets its ledger and the server's own reads in one
transaction. On Ctrl-C or SIGTERM the server takes on no further call
and waits for those that run.

## 6. What is tested, and where it does not hold

Tested, in `crates/*/tests`, on a new lake and on names without
meaning: each rule of section 4 by the code of its refusal; who and why
in the snapshot; facts in the ledger and a person's word; lineage down
to columns and facts through views, and its change when a view it
reads is replaced; a kept table followed row by row, across a change
of its columns, with its history; kept tables that read each other; a
load, a reload with deletes at the source, and a reload with nothing
new; checks and measures run by what they read; six calls at once that
declare one property, of which one passes. Walked over MCP on a
running server at 250,000 rows: each call under 0.2 s on a debug build.

Where it does not hold:

- **An `UPDATE` or a `MERGE` leaves no lineage on the table it
  writes.** The plan crate reads the rows of an `INSERT` and of a
  `CREATE TABLE AS`, not the expressions of an `UPDATE`. A kept query
  that reads such a table is still brought up to date, since the write
  itself is seen; what is missing is which columns and facts the
  updated values came from.
- **Where the plan is not read down to columns**, the edges name the
  tables it scans and one edge says why (`source_kind = 'unread'`).
  Such a view counts as reading everything: its result is brought up
  to date in every call that writes. Read down to columns are, beside
  the plain operators, a recursive expression, a `VALUES` list and a table function over the
  rows of a subquery (`unnest` of a list a fact holds).
- **A write and its results are two snapshots.** The lake read as of
  the write's snapshot shows the results of the write before it.
- **A write that leaves nothing to measure** has no results snapshot:
  a lake stopped right after one is measured whole when it opens.
- **A macro's body is not in the lineage**, only that a view calls
  the macro. Which macro a macro calls is not known, so a call that
  creates, replaces or drops any macro brings up to date every kept
  query that calls one.
- **A kept query that reads the engine's catalog** (`duckdb_columns()`
  and the other functions named `duckdb_…`) is brought up to date by
  every call that creates, replaces, alters or drops a table, a view or
  a macro, or changes a comment on a table or a view: which entries it
  reads is not known.
- **A kept table without a key** is deleted and inserted whole when its
  rows differ, so the change feed shows every row. A view that returns
  floating point sums and states no key is written whole whenever a
  sum differs in its last digits.
- **A kept table's columns** come in the view's order when it is
  created; a column added later comes last.
- **A file is read when the statement that names it is planned**, to
  find its columns, before the rule on its location can refuse the
  call. Nothing of a refused call is stored.
- **Another process that writes the lake** is not seen by lineage: its
  tables are measured and its views get edges only when a call here
  touches them.
- **A lake made by an earlier build** is not migrated: the ledger's
  tables differ.

## 7. Open

Left to the documentation, with nothing to build:

- **Running loads on a schedule.** A script sends the insert into
  `gloss.load` to the query endpoint.
- **How long the lake keeps snapshots.** Expiring them removes the
  change feed and the history an audit reads; compaction, or an archive
  before it, is operations with the lake's own statements, on a
  connection of the operator's and not through a call.

Not yet tested:

- kept tables for the outputs of the six-system case (143 tables, two
  loads), and an agent building with them;
- many readers beside the writer under load.

Later: sign-in and roles, a page for people, a data contract as an
export, other backends (their SQL would be read by a parser such as
polyglot, since they offer no plan), telemetry.
