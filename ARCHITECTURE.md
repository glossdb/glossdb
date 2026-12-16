# glossdb: the architecture

The design was run as a spike before it was built (a walk of 18 scenarios and a
benchmark; the spike is not in the repository). "Measured" = run by it
on 2026-12-06 with the product's engine (DuckDB 2.0.1, DuckLake 08089b16dc), DuckDB-file
catalog. The catalog for several processes is PostgreSQL 18.

## The idea

1. A call is the caller's SQL in one transaction, committed with who and why. Only the
   engine's own error stops it. We refuse nothing; what is wrong shows red. A call is
   committed once its transaction is: the server's work after it does not change that.
2. What DuckLake records, we read and do not store again: comments, views, who, why,
   when, the snapshot that last changed each table and view.
3. Tables exist in one place: where a source's files land. Everything above is a view:
   a view of an output, a check, the row view that marks the stated filters a row breaks.
   A view cannot be outdated; its state is computed when someone asks.
4. No measurement is stored. The state of a table, a view or a check is computed when
   it is read, now or as of a load (`FROM <view> AT (VERSION => n)` gives the definition
   and the data of snapshot n, run). The answer to a call carries the fresh state of
   what the call changed. Stored is only what the lake does not show by itself: the
   outcome of a load (rows delivered, the lines of a file its reader left out, or the
   engine's error), and that the engine refused a row view, until it no longer does.

## What happens when

| Event | What the server does after the call |
|---|---|
| A load is asked for (`INSERT INTO <source>._gloss.load`; think of a cron job) | reads the source's files into its tables (a delivery is `full`, `patch` or `append`: merged by the stated key, or inserted; a new column is added), then stores the outcome of the load |
| An agent changes a source's build view | rebuilds that table at once from the file as it is |
| An agent or a person states a filter or a key | rewrites the row view (its text holds the values, so it reads as of a snapshot), and answers with the rows that break it |
| Rows of a table change (a load, an insert, a rebuild) | answers with the table's rows, the rows that break each stated filter, the checks that read the table through any views between, and each view of an output above it, read to the end: its rows or the engine's error |
| A check is created or replaced, or a fact is stated on it | runs that check for the answer |
| A view is replaced | as rows changed: the rows that break its stated filters, and the checks that read it |
| Another view is created, a table or view is dropped | reads no data: answers with each view above the change that the engine no longer accepts |
| Anything else is stated | nothing is read for the answer |
| A source or an output is created or dropped (`CREATE SCHEMA <name>`, `DROP SCHEMA <name> CASCADE`) | in the call, right after the engine created the schema: adds `<name>._gloss` with its tables. A dropped schema takes its `_gloss` with it |
| A view is created or replaced | in the call, right after the engine ran the statement: reads the view with polyglot-sql, to see that its lineage can be read; a view that cannot be read stops the call, which is rolled back. After the commit the server reads it again for its model (the column edges); the reading at the door itself is not kept |
| A question or a decision is recorded | nothing |
| Someone wants the state now | queries the view: the output's, the check, the row view |

**After a call the server makes one plan from what the call changed, and runs it once.**
DuckLake's record of the call's snapshot names the tables and views that came, went,
were defined or got rows. With the server's model of who reads whom this gives the
sources and outputs the call concerns: those it touched and those of the views above.
Their facts are read once, each schema by its name. From them: the tables to fill (a
source's when a load was asked for or its build view came, new or with a new text; a
output's when its build view came or reads something the call reached; a view with
something stated on it and no table yet counts as come), ordered so that a
table is filled after the tables its view reads; then the row views to write, where a
table has none or its stated filters give another text. The tables are one
transaction, the row views a second. The engine's
error ends a transaction, so where it refuses a step, those before it run once more and
are committed, and the work goes on after it: a step runs twice at most. What was refused
is stored in one snapshot at the end, each as that thing's result with the engine's words.
A refused row view is tried again after each call that concerns its source or output; when
it is no longer refused, that is stored as its outcome. Nothing
looks for work a call did not cause: there is no record of runs and no pass that asks
whether something is current. The metadata of a source the call does not concern is not read.

**The answer runs what the call changed and nothing else** (the table above). A fact on
a column of an output ran 15 checks before, 2.4 s of 3.1 s, to report nothing that
could have changed; it now reads no data (measured below).

## The layout in the lake

| Schema | Holds | Files in storage |
|---|---|---|
| `<source>` (top level, e.g. `erp`) | the tables its files land in | `erp/<table>/…` |
| `<source>._build` | the views that fill those tables | none |
| `<source>._checks` | its checks | none |
| `<schema>._rows` | the server's: the row view of each table and each view of an output a rule is stated on, under the table's name | none |
| `<output>` (top level, e.g. `planning`) | its views: what its owner asked for; later a table | none; later `planning/<table>/…` |
| `<output>._build`, `<output>._checks` | steps towards its views; its checks | none |
| `<source>._gloss`, `<output>._gloss` | our metadata about this one source or output: what is stated on the schema, its loads, the questions about it with their decisions and remarks, what the server did for it (results, and the lines of a file a load left out). 7 tables, made by the server in the call that creates the schema | a directory of its own under a generated id (small; inlined in the catalog by default) |
| `gloss` | what belongs to no source: the vocabulary (the names a stated fact may carry), the reads an agent or a person calls. No stored object reads the metadata of every schema: a read takes the schema (`gloss.facts('<schema>')`), and the server generates its statements for the schemas a call concerns. `gloss._lib` holds what our own statements and the generated row views call (names, the rules of the filters), apart from what agents call | `gloss/…` (small; inlined in the catalog by default) |

One rule follows from DuckLake: **a delivered table belongs in a top-level schema.** DuckLake
puts a top-level schema's files under its name and a nested schema's under a generated
id (seen in the spike's catalog), and its access control is the storage's, by path. With
the delivered tables only at the top level, one source or output is one path, and our
metadata about it has a path of its own. We do not refuse a table elsewhere; the served
context says where it belongs.

The engine's catalogs name a nested schema by its last part only, so `_build` of two
sources looks alike there. Schemas and their parts are read from DuckLake's own tables
(`gloss.schemas`, `gloss.objects`).

**polyglot-sql runs on threads of its own.** It calls itself once for each nested part
of a statement and not every pass of it grows its stack: on a
thread of 2 MiB, 200 nested subqueries end the process (run on 0.14.9: the copy of the tree). The door
runs it on a rayon pool whose threads have a 256 MiB stack; there polyglot's own guard
on depth answers first (measured: 400 branches are read, 800 are refused). Experimental:
to take out when polyglot reads deep statements on an ordinary stack.

**How a lake is started.** On one machine by its folder (`--workspace`). A deployment by one file of DuckDB
statements (`--init`; `init.sql` is the one of the image): what the engine can configure is configured in its
own language, so another store, secret or extension is a line in that file and no code of ours. Each `${NAME}` in it
is a variable of the environment, put in place as a SQL string before the engine reads the file
(`crates/engine/src/start.rs`); the engine takes no prepared parameter in `CREATE SECRET` or
`ATTACH`, and a secret is not to stand in a variable of the engine. The file attaches the
lake and then closes the engine to all but the places it names, as DuckDB's guide "Securing DuckDB" prescribes; the
file of certificate authorities is one of them, since a closed engine cannot check an HTTPS connection without it. A
caller sees a secret without its value.

**A function of ours inside the engine.** What a read needs and SQL cannot do by itself
is a function the server registers when it opens the lake (`crates/engine/src/function.rs`;
the functions are in `crates/core/src/functions`). It is compiled into the server, not a
loadable extension, and is there for every connection. The engine's memory stays on the
engine's thread: a function gets copies of its rows and hands back owned texts. The first
is `gloss_lineage(query, named)`: what a query reads, column by column, each source by its
place in the lake, from the view's text, the columns and the texts of the macros as they are. The server runs it
once per view when the view or something below it is defined, and keeps the result in its
model (below). Two reads follow the model: `gloss.column_lineage('<schema>', '<view>')`
follows a view's columns back to the columns of tables, through everything between and
across schemas, value sources and row-deciding columns apart; `gloss.column_impact('<schema>',
'<table>', '<column>')` is the same from the other end. Neither runs polyglot-sql: they are
recursive reads over the model's column edges of what is on the way (`gloss.upstream` and
`gloss.downstream` say which). A view that could not be read is a row of the answer.
Experimental; it may become a function or an extension of its own.

**What polyglot-sql reads is the text DuckDB prints.** DuckLake keeps a view's text with every join, condition and
branch of a set operation in brackets, a lateral subquery without the word, and a named value list inside a query of
its own. polyglot-sql 0.14.9 reads these forms as it reads the written ones: of 99 usual queries, written and as
stored, none loses a column that decides its rows.

**A macro's text is read in place of its call.** polyglot-sql does not follow a call to what the macro reads. So the
server puts the macro's text there before it reads the query, the parameters as NULL and the call's arguments beside it:
`FROM o.m(t.k)` as `(SELECT * FROM (<text>) WHERE (t.k) IS NOT NULL)`, since an argument decides rows, and `o.f(t.c)` as
`coalesce((SELECT <text>), t.c)`, since it is part of the value. Putting the arguments into the text would need defaults, named
arguments and care with aliases, and gives nothing more. The column edges hold no macro; `gloss.upstream` names them.

**The metadata follows the schemas there are.** A statement that polyglot-sql reads as
`CREATE SCHEMA <name>` gets `<name>._gloss` and its tables right after the engine ran
it, in the caller's transaction, so the statements after it can write there. That is
the only way a schema gets it.

**A read of the metadata names its schema first.** The reads on it (`gloss.facts`,
`gloss.checks`, `gloss.unspecified`, `gloss.open_questions`, `gloss.results`,
`gloss.broken_views`, `gloss.contract`, `gloss.odcs`) are macros in `gloss`, one definition
each, that take the source or output. A table of the metadata is read like any other,
`<schema>._gloss.<table>`; where the schema is a value, through the engine's `query(...)`
(`gloss._lib.rows`). After a call the server reads the
facts of the schemas the call concerns with one generated statement that names each.

**The graph: a thing is a name and its kind, and an edge is a sentence.** A thing is a place, `<schema>.<part>.<name>`, and one of
table or view, table macro, scalar macro: the three name spaces of the engine. Its id in DuckLake is a version of it, new
with every replacement, and identifies nothing here. An edge goes from what depends to what it depends on:

| thing | relationship | needs | follows from |
|---|---|---|---|
| a view | `reads` | a table, a view, a macro | the text of the view |
| a macro | `reads` | a table, a view, a macro | the text of the macro, in each of its forms |
| a table | `filled by` | a view | the newest comment on the view, its property `table` |

An edge follows from one text or one comment, so it does not change when something else comes or goes; a name nothing belongs to is a
thing that is not there, dropped or not filled yet. That holds because texts have full names. A name without
its schema the engine looks up each time the view runs, beside the view and then in `main`, and in a macro beside the view that calls it; no setting
of DuckDB turns that off (`search_path` adds to it). So the door takes no view or macro that names something of the lake so, and no macro
with the name of an engine function, which would take the function's place in the views beside it. What is left: a table named in a
string (`query_table('…')`, `query('…')`) is in no edge, and the column that comes from it is `not read`. The server's own macros are not in the graph.
Considered and not taken (16 December 2026): a graph library in Rust (petgraph: a walk under 1 ms where SQL takes 2 to 5 of a call of
about 120, for a second copy whose answers go back into SQL) and a loadable extension.

**The server's model: what DuckLake does not record, in memory.** An in-memory database
attached to the engine, `gloss_model`, seen by every connection, with the names of the engine's functions and three tables keyed by
the thing: `edge` (above), `column` (a view's columns with types, as the engine binds it) and `column_edge`
(each column of a view with the columns its value is made from, and the columns that
decide its rows, as polyglot-sql reads the text, and `*` for each table or view whose rows it reads). A column of a table the server fills is the one of the same name of
the view that fills it: that follows from these tables and is not kept. A column ends at a table nothing of the lake fills, or at the view
itself where the view makes it from constants or reads nothing of the lake (a file); a place polyglot-sql follows to no table is
a row that says so. Nothing DuckLake records
is copied: objects, a table's columns, comments, who and why are joined in from DuckLake.
It is of now only and made again at every start; nothing of it is written to the lake.
DuckLake says when definitions moved (`schema_version` of a snapshot moves with every
table, view, schema or comment and with no row) and what moved (`begin_snapshot`,
`end_snapshot`). The server fills the model when it opens the lake, and brings it up to the lake
after each commit of a writing call (the caller's, the tables', the row views') before it reads on: the texts of what came are parsed,
and the views that came or sit above a changed definition are asked from the engine
again, by their names in a variable, so that it binds them and
no other; with their columns known, the same views are read by polyglot-sql for their
column edges. In a transaction of its own: the engine lets one transaction write one
database.

**One walk for a change.** `gloss._lib.reached` starts at what a call changed and goes along `reads` always and along `filled by` where
rows changed and the tables are still to be filled. It says whose columns to read again, which tables to fill and what to
read for the answer. A table is filled after all it depends on that is filled too, by `gloss.upstream`.

**The reads are five layers, each reading only those before it.** Names: `gloss.schemas`,
`gloss.objects`, `gloss.columns` (never asks the engine). Facts: `gloss.facts(schema)`.
The graph: `gloss.upstream`, `gloss.downstream`, `gloss.column_lineage`,
`gloss.column_impact`. State: `gloss.checks`, `gloss.unspecified`, `gloss.open_questions`,
`gloss.results`, `gloss.broken_views`. The contract: `gloss.contract`, `gloss.odcs`. From
the facts up each takes its schema. The graph does not read the facts: a row view's edges
come from its text like any view's.

## The structures

| Structure | Leans on | Ours |
|---|---|---|
| The call: writing, with who and why; or reading, in a read-only transaction | DuckDB transaction, `set_commit_message(author, reason)`; `BEGIN TRANSACTION READ ONLY` | 4 statements; 1 |
| Stated facts, now and as they were, with who and why | `ducklake_tag`, `ducklake_column_tag`, `ducklake_view_column_tag`; `json_each` | `gloss.facts('<schema>')`, one definition |
| Schema comment, question, remark, decision, load request, result, rejected line, per source and output; the vocabulary, one for the lake | polyglot-sql at the door, to see a schema being made | 7 tables per schema and the empty part `_rows` and 1 in `gloss`, written by inserts |
| **A view read at the door**: whether polyglot-sql can read its query, so that its column edges can enter the model | polyglot-sql (`analyze_query`), given the columns the engine has for each table the query names (`DESCRIBE`, inside the caller's transaction) | nothing. The row views the server writes are not read there; like every view they are read for the model after the commit |
| The model: what a table and a column are (`grain`, `role`, `fact_type`, `additivity`, `unit`, `hierarchy`, `validity`, `codes`, `empty_means`, `derivation`, `classification`) | stated facts, their names and shapes in `gloss.vocabulary` | `gloss.unspecified('<schema>')`: what of it nobody stated for a source's tables and the columns a view names, and for an output's views |
| Stated filter (`required`, `allowed_values`, `minimum`, `maximum`, `pattern`, `references`; may name another column of the row) | JSON in the column's comment; macros. `leave_out` beside them names the filters, on the table the key, whose rows an output leaves out: without it a rule marks its rows and passes them on | 1 generated view per table: each row with the filters it breaks (`breaks`) and those of them that leave it out (`left_out`) |
| **The graph: who depends on whom, and column by column**, and the columns of views | DuckDB's parser (`json_serialize_sql`) over the text of each view and macro, once; `duckdb_columns()` asked by name; polyglot-sql for the columns' sources; DuckLake's record of what began and ended | `gloss_model.edge`, `gloss_model.column`, `gloss_model.column_edge`, in memory; `gloss.upstream`, `gloss.downstream`, `gloss.column_lineage`, `gloss.column_impact` |
| What did a load change | DuckLake's change feed (`ducklake_table_changes`) | `load_changed` in the answer, `gloss.load_change` |
| What a call makes the server do | `snapshots().changes` of the call's snapshot, the graph, the facts of the schemas it concerns | `plan/*.sql`: one plan, run once |
| Reads for people and agents: check state, what moved, contract state, ODCS | | views |

Every question about what depends on what is a recursive read over `gloss_model.edge`:
what a contract rests on, what a change to a table affects, in which order to fill tables.

Spike size: 375 lines of SQL in 18 files, 251 lines of Rust for the call and the loop.

## Measured

- The walk: 18 scenarios, the two expected engine errors, all three units current at the
  end, the change feed shows exactly the rows a delivery moved. A comment on a source no
  longer reads its file (81 snapshots instead of 87).
- Following the edges to the end on 10,000 objects in 10 layers: 316 ms for 9 million
  pairs; a question on the result 1 ms.
- What reads and writing calls cost on a lake of 363 views, before and after the
  server kept a model: `docs/telemetry.md`.
- The walk: a check added red is in that call's answer; a dropped column turns the
  check that names it red in the answer of the call that dropped it; a check read now
  and as of the snapshot before a load gives 0 and 1. The ledger holds 24 rows at the
  end (about 800 before).
- State when asked, 20 million rows per table, local disk: rows and two stated filters
  of a source table 35 ms; an output's view that joins two such tables, with one filter and
  two checks, 232 ms; one check of it 4 ms; `SUMMARIZE` of one table 233 ms.
- An output kept as a view, with a filter stated on its column: it follows a tightened
  filter of its source at once, and is counted and summarised like a table.
- A delivery with a new column: the source's table takes it in the same snapshot as the
  rows (the build view reads the file without a column list); it shows in the snapshot's
  changes and in the table's summary. The output's view runs again and is unchanged.
- A comment on a view's column is taken and its history kept (`ducklake_view_column_tag`).

## By design: fail fast and loud

1. **A view that reads a dropped or renamed column fails with the engine's error** for
   everyone who reads it. That is the red output. The call that dropped the column
   gets every view above it back as broken, without a row being read (walk 8), and
   `gloss.broken_views('<schema>')` lists such views with who dropped the column and why.
2. **A `full` or `patch` delivery that repeats its key stops the load, the first as every later one.** DuckDB removed that check from
   `MERGE` in 2.0.1 on purpose, for speed (duckdb/duckdb#28701: "trades correctness for
   performance", a proper fix planned for 2.1; our report is #29861). Until then one
   generated statement before the `MERGE` raises the error.
   **A value that does not fit the type its column has stops the load the same way**: the
   engine would round it without a word. **A stated key with a column the table does not have**,
   new, renamed or misspelled, is the engine's own error on the `MERGE`: a new column of a
   delivery is added to the table, one of the key is not, since no row that stands has a value
   for it. The table stays as it was; the reason is the load's outcome.
3. **A build view that names its columns does not see a new column of its file.** That
   is what the agent wrote.
4. **What is not designed gets the engine's error or a red result**, no special path.

## Open

1. **A call that changes rows of a table runs every check that reads it**, through any
   views between. On the six-system lake an insert into one source table runs 20 checks,
   2.9 s of the call. Not looked at: whether a check should run only above the columns
   that changed.
2. The benchmark's call is slower on 100 tables than on 1,000; not looked into.

## Looked at and not used

- **Graph queries (SQL/PGQ, community extension `duckpgq`)**: installs on 2.0.1, but its
  syntax (`CREATE PROPERTY GRAPH`, `MATCH`) is not parsed there (run). It is also not
  stock DuckDB.
- **SPARQL in memory (a Rust library)**: not run. The questions are all "what is reached
  from here"; one recursive query answers them, and the answer has to be joined with
  runs, results and facts, which live in the lake.
- **Triggers and materialized views**: `CREATE TRIGGER` is refused on DuckLake tables;
  `CREATE MATERIALIZED VIEW` is a syntax error (run on 2.0.1).

## Backlog

Known gaps and ideas for later are the issues on GitHub under the milestone `v0.4.0`, one list for all pages.
What a caller receives is in `docs/errors.md`; logs and traces in `docs/telemetry.md`.

## Decided by the lead (binding)

1. PostgreSQL 18 for several processes; a DuckDB file for one user. One process is one
   DuckDB instance on the shared lake; one error enum.
   One user, one process for now: no queue, no lock and no retry of ours; the engine's error is the answer.
   The server's own model in memory is brought up to the lake by one call at a time.
2. No extension, no branching, no facade in front of DuckDB's connections. SQL in its own
   files; a step is one set-based statement; temporary tables under a fixed prefix.
3. We do not refuse what is wrong with the data or with what was stated. Checks turn red; the
   business decides. One acceptance rule (10 December, widened 9 December to every `CREATE`): what
   creates something enters the lake only if polyglot-sql can read the statement, and a view
   only if its lineage can be read too; the engine judges the SQL first and its error stands,
   and the call that sends what cannot be read is rolled back with polyglot-sql's words and
   one fixed sentence. Widened on 16 December: a view or a macro names each table, view and macro of the lake with its
   schema, and a macro does not have the name of a function of the engine. A repeated key is an error
   of the load.
4. What DuckLake knows is read from DuckLake. Facts hold by name. A caller types a name
   as an engine list or struct; we parse nothing. DuckLake records a table's columns and
   not a view's: a view's columns are read from the engine's catalog (`duckdb_columns()`),
   as the engine binds the view, asked by name when the view or something below it was
   defined and kept in memory until the next such change (10 December). A column's fact
   ends with the column.
5. A source states what a delivery is: `full`, `patch` or `append`. The key is the stated identity of a row. Loads arrive in batches; a
   source is read only on a load; an output states freshness.
6. An output is views. Tables are where sources land. A source and an output each have an owner, a
   person, and a contract: what is stated on the schema and its tables or views, which its owner accepts
   (`status` `active`, stated by a person). A source's contract says what the data is; an output's what is wanted. State is computed when asked;
   no measurement is stored. Filters are per row of one table.
7. ODCS is for people too. The served context tells an agent to run a check's query
   before adding it. OpenTelemetry for logs and traces.
8. Access control later; no partial steps now. The roles are the actor model and are not part of that; how they work is ordinary work.
