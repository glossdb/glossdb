# Architecture

Status: proposed, not built. The code in `crates/` predates it and is
replaced by it. Measured on DuckDB 2.0.1 with DuckLake 1.1; "measured"
below means a test on that release, on the tables and views agents
built in five evaluation cases (157 objects).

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
| What kind of statement is this, and what does it write? | the bound plan (`json_serialize_plan`): a typed target for `INSERT`, `UPDATE`, `DELETE`, `DROP`, `CREATE VIEW`, `COMMENT ON`, `ALTER`, `SET` | yes |
| What does a query read, column by column, and which facts? | the bound plan: views and macros expanded to scans of lake tables; a fact read is a scan of the ledger filtered on its subject and property | 97 of 99 plans read, 840 column types equal to the catalog's, 25 of 25 fact reads named |
| Does a query read a file? | the parsed tree (`json_serialize_sql`): a table function node | yes |
| What did a commit change? | the lake's snapshot (`changes`) | yes |
| Which rows and values changed? | the lake's change feed (`table_changes`): inserts, deletes, and each update with the row before and after | 250,000 rows: 0.01 s |
| Who, and why? | the snapshot's author and message | yes |

Two limits, both measured:

- A plan that scans a file cannot be serialized (`read_csv`,
  `read_parquet`, `read_json`), and neither can any view built on such
  a view. Section 3 turns this into the rule for sources.
- The change feed has no entry for a transaction that is still open.

The plan's JSON can change with a DuckDB release. Releases are rare
and the pin is ours: the plan is read in one crate, whose tests take
their plans from the pinned engine. An operator or
expression that crate does not know is an error, not a guess, and each
column reference is checked against the type of the column it lands on.

## 2. The data model

A **dataset** is a schema of the lake. The ledger is the schema `gloss`
and covers the whole lake.

A **subject** is what a fact, a measurement or a lineage edge is about:
a dataset, an object in it, or a column of an object. It is stored as
its parts (schema, object, column). The written form `'s.t.c'` is
parsed once, where a caller hands it in.

| Thing | What it is | Stored as |
|---|---|---|
| Source | a place outside the lake: a name and a location | a row of the ledger |
| Kept query | a query the lake keeps and the server runs: a view | the lake's view, versioned by the lake |
| Result | what a kept query returned at a snapshot | rows of a table, a count, or numbers (section 3) |
| Property | a key a fact may carry, with the shape of its value | a row of the ledger |
| Fact | a stated assumption on a subject, with who and why, and the decision it rests on | a JSON comment in the lake; every statement of it a row of the ledger |
| Question, decision, approval | what a person is asked, answers and signs | rows of the ledger |
| Lineage edge | an output column, a source (a column, a fact, a source outside the lake), and whether the source flows into the value or decides the rows | rows of the ledger, written when a kept query is created or changed |
| Measurement | one number about a subject, or a part of it | rows of the ledger |

Every row carries the snapshot that wrote it; the lake provides that
column (`snapshot_id`), so the ledger stores no snapshot number of its
own.

## 3. Kept queries and their results

One mechanism covers loading, building, checking and measuring: a view
is the kept query, its comment says what the server keeps of its
result, and the server stores that result.

| The view's comment carries | The query reads | The server keeps | Brought up to date |
|---|---|---|---|
| `load` | a source outside the lake | the rows, as a lake table | when a caller asks, or when the load is older than its target age |
| `table` | lake tables | the rows, as a lake table | in the call that changed something it reads |
| `check` | lake tables | the count of rows, and a few of them | the same |
| `measure` | lake tables | the numbers it returns | the same |

**The view and its table are two objects.** DuckDB stores nothing for
a view: every read computes it again. The table is what the server
adds: the rows the view's query returned, kept up to date. Callers read
the table. A view without such a comment stays a plain view, computed
on every read.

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
explicit, recorded act. How old a load may be is a target on a
measure, the age of the newest load.

**A result table is brought up to date by comparison**, not replaced:
delete the rows the query no longer returns, update the rows whose
values differ, insert the new ones, matched on the table's stated
`key`. Without a key every row is deleted and inserted, and the call's
answer says so. Measured on 250,000 rows: 0.05 s; a reload that brings nothing
new adds no snapshot, so facts, measurements and approvals stay bound
to the same data. A replaced table (`CREATE OR REPLACE`) is a new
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
are reads of the feed; they are not stored a second time. A
measurement that differs from the one before it is drift as well. Its
cause is read through lineage: of the facts a write restated, those
upstream of the column that moved.

## 4. A call

A call is one transaction and adds one snapshot. Its stages, each with
typed input and output:

1. **Analyse.** Each statement's bound plan: its kind, what it writes,
   what it reads. The parsed tree where the plan cannot be had.
2. **Admit.** Rules over the analysed statement: the engine's switches
   and the ledger's own rows are closed; a file is read only in a load
   under a declared source; a write carries a reason.
3. **Execute**, in the transaction.
4. **Derive.** Facts from the comments the call changed. Lineage from
   the plan of each kept query it created or changed. Comments of a
   replaced object carried over.
5. **Validate**, on the state the call leaves: a comment's shape, a
   property declared once, a person's word not replaced by an agent.
6. **Bring up to date.** What lineage names downstream of the call's
   changes, in dependency order: result tables by comparison, then
   checks and measures. A result table whose query now fails refuses
   the call and is named in the refusal: a stored table equals its
   query at its snapshot. A check or a measure whose query fails is
   recorded as a finding.
7. **Commit**, with the caller and the reason.
8. **Answer.** The snapshot, the facts stated, the checks not green,
   what moved, and from the change feed what changed.

## 5. Crates

| Crate | Owns | Depends on |
|---|---|---|
| `engine` | DuckDB and the lake: the writing connection and its queue, reading connections, the transaction, results, snapshots, the change feed, the raw plan | DuckDB |
| `plan` | the bound plan and the parsed tree as Rust types: what a statement is, writes and reads; column lineage | nothing of ours |
| `core` | the data model as types, the ledger's schema, the stages of a call | `engine`, `plan` |
| `server` | the interfaces, the caller's identity, the record of calls | `core` |

**Writes** go through one queue to one task that owns the writing
connection. The queue is bounded; a call that finds it full is refused
at once. The ledger's rules need this: two transactions that insert
into the same table both commit (measured), so two calls that each
declare the same property would both pass their own check. **Reads**
run on
their own connections beside it. A commit that conflicts with another
process writing the lake is retried a bounded number of times; repeated
conflicts open a circuit breaker and writes are refused until it
closes.

## 6. The rebuild

| Crate | State |
|---|---|
| `plan` | built: statement kinds and targets, column lineage with facts, the parsed tree for file reads |
| `engine` | built: the writer and its queue, readers, retry and pause on conflicts, statements split by the engine |
| `core` | next. It replaces `crates/lake` |
| `server` | then moved from `crates/lake` onto `core` |

`core` is built in the order of a call's stages. What it takes over
from `crates/lake`, as behaviour and with its tests: a write carries a
reason; a comment is checked as facts (declared keys, shapes, `reason`,
`decision`); the ledger rows with who and when filled in by the server;
a property declared once; a fact a person stated is not replaced by an
agent; a confirmed value is stated again with its decision; the
comments of a replaced object carried over; a check's count with a few
of its rows. What it does not take over: the rules on a statement's
words (`text.rs`, `closed`, `kept`), which become rules on the plan;
checks and measures written in a second snapshot; the comparison of
two versions by key, which the change feed replaces; sums of floating
point numbers compared for equality.

Measured for it already: a plan sees objects created earlier in the
same open transaction; the state before a call is read inside it with
`AT (VERSION => n)`; statements of one call are analysed one by one,
each before it runs, since a later one may depend on an earlier one.

## 7. Open

Left to the documentation, with nothing to build:

- **Running a load again.** A full reload is a script that sends the
  statements to the query endpoint.
- **How long the lake keeps snapshots.** Expiring them removes the
  change feed and the history an audit reads; compaction, or an archive
  before it, is operations with the lake's own statements.

Not yet tested:

- result tables for outputs at the size of the six-system case;
- lineage of a fact read whose subject is computed, and of the two
  plan shapes the spike refused (`IN (subquery)`);
- how a view names its table.

Later: sign-in and roles, a page for people, a data contract as an
export, other backends (their SQL would be read by a parser such as
polyglot, since they offer no plan), telemetry.
