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
| A load is asked for (`INSERT INTO <source>._gloss.load`; think of a cron job) | reads the source's files into its tables (a delivery is `full`, `patch` or `append`: the table becomes the delivery, or it is merged by the table's key, or inserted; a new column is added; where one table is stopped, no table of that source moves), then stores the outcome of the load |
| An agent changes a source's build view | rebuilds that table at once from the file as it is |
| An agent or a person states a filter or a key | rewrites the row view (its text holds the values, so it reads as of a snapshot), and answers with the rows that break it |
| Rows of a table change (a load, an insert, a rebuild) | answers with the table's rows, the rows that break each stated filter, the checks that read the table through any views between, and each view of an output above it, read to the end: its rows or the engine's error |
| A check is created or replaced, or a fact is stated on it | runs that check for the answer |
| A view is replaced | as rows changed: the rows that break its stated filters, and the checks that read it |
| Another view is created, a table or view is dropped | reads no data: answers with each view above the change that the engine no longer accepts |
| Anything else is stated | nothing is read for the answer |
| A source or an output is created or dropped (`CREATE SCHEMA <name>`, `DROP SCHEMA <name> CASCADE`) | in the call, right after the engine created the schema: adds `<name>._gloss` with its tables. A dropped schema takes its `_gloss` with it |
| A view is created or replaced | in the call, right after the engine ran the statement: where its query can name something of the lake, binds it once more by itself, which finds a name without its schema and a view that reads itself. After the commit the server reads it for its model (its columns and what each is made from) |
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
are committed, and the work goes on after it: a step runs twice at most. With a refused table go the
other tables of its source or output: none of them is committed. What was refused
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
| `gloss` | what belongs to no source: the vocabulary (the names a stated fact may carry), the reads an agent or a person calls and the table that lists them (`gloss.reads`). No stored object reads the metadata of every schema: a read takes the schema (`gloss.contract('<schema>')`), and the server generates its statements for the schemas a call concerns. `gloss._lib` holds what our own statements and the generated row views call (names, the rules of the filters), apart from what agents call | `gloss/…` (small; inlined in the catalog by default) |

One rule follows from DuckLake: **a delivered table belongs in a top-level schema.** DuckLake
puts a top-level schema's files under its name and a nested schema's under a generated
id (seen in the spike's catalog), and its access control is the storage's, by path. With
the delivered tables only at the top level, one source or output is one path, and our
metadata about it has a path of its own. We do not refuse a table elsewhere; the served
context says where it belongs.

The engine's catalogs name a nested schema by its last part only, so `_build` of two
sources looks alike there. Schemas and their parts are read from DuckLake's own tables
(`gloss.schemas`, `gloss.objects`).

**How a lake is started.** On one machine by its folder (`--workspace`). A deployment by one file of DuckDB
statements (`--init`; `init.sql` is the one of the image): what the engine can configure is configured in its
own language, so another store, secret or extension is a line in that file and no code of ours. Each `${NAME}` in it
is a variable of the environment, put in place as a SQL string before the engine reads the file
(`crates/engine/src/start.rs`); the engine takes no prepared parameter in `CREATE SECRET` or
`ATTACH`, and a secret is not to stand in a variable of the engine. The file attaches the
lake and then closes the engine to all but the places it names, as DuckDB's guide "Securing DuckDB" prescribes; the
file of certificate authorities is one of them, since a closed engine cannot check an HTTPS connection without it. A
caller sees a secret without its value.

**Column lineage is read from DuckDB's own plan.** `json_serialize_plan` gives the plan of a query as the engine bound it, before it is
optimised: every name is resolved, stars and macros are replaced by what they stand for, and an expression refers to a column by its
position below. The server follows it from the top to the tables (`crates/core/src/plan.rs`): for each column the columns its value is made
from, and for the query the columns that decide its rows; what it sorts by is among them, since a `LIMIT` in a view above takes its rows in that order. The text is read as a stream; of an expression only the positions it refers to are kept.

A plan on the lake itself would go through every view below, to its tables: up to 70 MB for a lake of 350 views. So each view is
planned over **stand-ins**: `gloss_shape`, an in-memory database with every table and view of the lake again as an empty table with its columns, and
every macro. There a view is a table, and the plan ends at what the view's text names. It is attached `HIDDEN`, so the engine's lists do not have
it. A stand-in lacks what DuckLake gives each row beside its columns (`snapshot_id`): a text that names one is planned on the lake.

The views are read side by side, each on one of several connections, on threads whose stack holds a deep plan.

Compared on 45 lakes (16 December 2026): one step at a time and followed through, the same sources as the full plan of each view on the lake for 20,571 of
20,575 columns of 1,342 views, and the same columns that decide the rows for all of them. The four come from constants in a view of their own: the server names
that view, where the full plan has no name for it. That comparison walks both plans alike, so it does not show an error of the walk. Changing the values of a column does: where a view's rows change, the column has to be
in its lineage. Found in 22,000 trials on the lakes and, on 17 December, in 170,000 on 1,200 made queries (60 forms, each read by 10 others, as a view and as a subquery): none missing.

What it does not do: the engine writes no plan of a query that reads a file, so a column ends at the build view that reads it (#326), and a view that
reads a file and a table is `not read`. A subquery that aggregates over rows matched to the outer one, `(SELECT max(r) FROM d WHERE d.k = t.k)`, is a join
in the plan: `t.k` is among the columns that decide the rows, not among those of the value.

polyglot-sql read the views' texts from 9 to 16 December 2026. Left, because it resolves names and stars by itself, beside the engine: macros had to be put in
place of their calls, 77 of 2,076 views had a place it did not follow, and it needed threads with 256 MiB of stack.

`gloss.column_lineage('<schema>', '<view>')` follows a view's columns back to the columns of tables, through everything between and
across schemas, value sources and row-deciding columns apart; `gloss.column_impact('<schema>', '<table>', '<column>')` is the same from the other
end. They are recursive reads over the model's column edges of what is on the way (`gloss.upstream` and `gloss.downstream` say which).

**The metadata follows the schemas there are.** A statement whose plan is
`CREATE SCHEMA <name>` gets `<name>._gloss` and its tables right after the engine ran
it, in the caller's transaction, so the statements after it can write there. That is
the only way a schema gets it.

**A read of the metadata names its schema first.** The reads on it (`gloss.contract`,
`gloss.checks`, `gloss.questions`, `gloss.results`,
`gloss.broken_views`) are macros in `gloss`, one definition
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
of DuckDB turns that off (`search_path` adds to it). So the door binds a view's query once more by itself, where the engine does not look beside the view (not where the parser shows no table and only
the engine's functions: binding a view over a file opens the file again): it does not find the name, and its error is the
answer, with the full name (`Did you mean "s.t"?`). A view replaced by one that reads itself, which DuckLake takes, ends here too. A macro's names it looks for like that itself. And no macro has the name of an engine
function, which would take the function's place in the views beside it. What is left: a table in `main` is found without its schema, which nothing here
uses; a macro whose text cannot be bound without its arguments is seen when a view calls it; and a table named in a
string (`query_table('…')`, `query('…')`) is in no edge, though column lineage follows it. The server's own macros are not in the graph.
Considered and not taken (16 December 2026): a graph library in Rust (petgraph: a walk under 1 ms where SQL takes 2 to 5 of a call of
about 120, for a second copy whose answers go back into SQL) and a loadable extension.

**The server's model: what DuckLake does not record, in memory.** An in-memory database
attached to the engine, `gloss_model`, seen by every connection, with the names of the engine's functions and four tables keyed by
the thing: `edge` (above), `column` (a view's columns with types, as the engine binds it), `column_edge`
(each column of a view with the columns its value is made from, and the columns that
decide its rows, with `*` for each table or view whose rows it reads) and `gone` (the columns a view names that a table no longer has). A column of a table the server fills is the one of the same name of
the view that fills it: that follows from these tables and is not kept. A column ends at a table nothing of the lake fills, or at the view
itself where the view makes it from constants or reads nothing of the lake (a file). A view without a plan is a row that says why, in the engine's words.
Nothing DuckLake records
is copied: objects, a table's columns, comments, who and why are joined in from DuckLake.
It is of now only and made again at every start; nothing of it is written to the lake.
DuckLake says when definitions moved (`schema_version` of a snapshot moves with every
table, view, schema or comment and with no row) and what moved (`begin_snapshot`,
`end_snapshot`). The server fills the model when it opens the lake, and brings it up to the lake
after each commit of a writing call (the caller's, the tables', the row views') before it reads on: the texts of what came are parsed,
and the views that came or sit above a changed definition are asked from the engine
again, each by its name: first its columns, which are its stand-in, then its plan. The model is written in a transaction of its own: the engine lets one transaction write one
database.

**A view that names a column that is gone is found by trying.** The columns tables had and no longer have are put back into the stand-ins,
all but one: a view the engine then does not accept names that one. `gloss.broken_views` reads the result from the model. It names
the views that name the column, not those above them.

**One walk for a change.** `gloss._lib.reached` starts at what a call changed and goes along `reads` always and along `filled by` where
rows changed and the tables are still to be filled. It says whose columns to read again, which tables to fill and what to
read for the answer. A table is filled after all it depends on that is filled too, by `gloss.upstream`.

**The reads are five layers, each reading only those before it.** Names: `gloss.schemas`,
`gloss.objects`, `gloss.columns` (never asks the engine). Questions and facts: `gloss.questions`, what each is
about (`gloss._lib.subjects`), `gloss._lib.facts(schema)`.
The graph: `gloss.upstream`, `gloss.downstream`, `gloss.column_lineage`,
`gloss.column_impact`. State: `gloss.checks`,
`gloss.results`, `gloss.broken_views`. The contract: `gloss.contract`, every fact as one term with what
it rests on, the terms nobody stated (`gloss._lib.not_stated`), the questions and their answers. From
the facts up each takes its schema. The graph does not read the facts: a row view's edges
come from its text like any view's.

## The structures

| Structure | Leans on | Ours |
|---|---|---|
| The call: writing, with who and why; or reading, in a read-only transaction | DuckDB transaction, `set_commit_message(author, reason)`; `BEGIN TRANSACTION READ ONLY` | 4 statements; 1 |
| Stated facts, now and as they were, with who and why | `ducklake_tag`, `ducklake_column_tag`, `ducklake_view_column_tag`; `json_each` | `gloss._lib.facts('<schema>')`, one definition, served as the terms of `gloss.contract('<schema>')` |
| Schema comment, question, remark, decision, load request, result, rejected line, per source and output; the vocabulary and the list of reads, one each for the lake | the engine's plan of a statement, to see a schema being made | 7 tables per schema and the empty part `_rows` and 2 in `gloss`, written by inserts |
| **The names in a view**: each of the lake with its schema | the engine, which binds the view's query once more by itself, inside the caller's transaction | one fixed sentence under the engine's error |
| The model: what a table and a column are (`grain`, `role`, `fact_type`, `additivity`, `unit`, `hierarchy`, `validity`, `codes`, `empty_means`, `derivation`, `classification`) | stated facts, their names and shapes in `gloss.vocabulary` | the terms of `gloss.contract('<schema>')` without a value: what of it nobody stated for a source's tables and the columns a view names, and for an output's views |
| Stated filter (`required`, `allowed_values`, `minimum`, `maximum`, `pattern`, `references`; may name another column of the row) | JSON in the column's comment; macros. `leave_out` beside them names the filters, on the table the key, whose rows an output leaves out: without it a rule marks its rows and passes them on | 1 generated view per table: each row with the filters it breaks (`breaks`) and those of them that leave it out (`left_out`) |
| **The graph: who depends on whom, and column by column**, and the columns of views | DuckDB's parser (`json_serialize_sql`) over the text of each view and macro, once; `DESCRIBE` of each view; `json_serialize_plan` over the stand-ins for the columns' sources; DuckLake's record of what began and ended | `gloss_model.edge`, `gloss_model.column`, `gloss_model.column_edge`, `gloss_model.gone` and the stand-ins, in memory; the walk of a plan in Rust; `gloss.upstream`, `gloss.downstream`, `gloss.column_lineage`, `gloss.column_impact` |
| What did a load change | DuckLake's change feed (`ducklake_table_changes`) | `load_changed` in the answer, `gloss.load_change` |
| What a call makes the server do | `snapshots().changes` of the call's snapshot, the graph, the facts of the schemas it concerns | `plan/*.sql`: one plan, run once |
| Reads for people and agents: check state, what moved, contract state | | views |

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
2. **A `patch` whose delivery repeats its key, or whose table has no key, is not applied**: it cannot say which row
   it changes. DuckDB removed the check for a repeated key from
   `MERGE` in 2.0.1 on purpose, for speed (duckdb/duckdb#28701: "trades correctness for
   performance", a proper fix planned for 2.1; our report is #29861). Until then one
   generated statement before the `MERGE` raises the error. A `full` delivery reads no key: the table becomes the
   delivery by the difference of whole rows, and a key that repeats is a rule the row view marks (18 December).
   **A delivery is taken whole**: where the load of one table is stopped, no table of that source or output moves, and
   the outcome of each is stored.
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
   business decides. Two things do not enter the lake (16 December): a view or a macro that names a table, view or macro of the lake without its
   schema, where the engine's error is the answer, and a macro with the name of a function of the engine. The rule of 10 December, that a `CREATE` enters only if
   the server can read it, has no case since the engine's own plan is what the server reads. A repeated key is red
   and stops no load; only a `patch` that repeats it in its delivery cannot be applied (18 December, before: an error of every load).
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
   no measurement is stored. Filters are per row of one table. The contract is one read, `gloss.contract('<schema>')`, a row per
   term; `gloss.facts`, `gloss.unspecified` and the counts of a contract are gone, and an output states what was asked for as it
   was given (`specification`). A person's answer decides the term its question names in `subjects`, and no other: a fact no
   longer names a decision (18 December).
7. The served context tells an agent to run a check's query
   before adding it. OpenTelemetry for logs and traces.
8. Access control later; no partial steps now. The roles are the actor model and are not part of that; how they work is ordinary work.
