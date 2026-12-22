# glossdb architecture

The design was tested as a spike before it was built: a test of 18 scenarios and a benchmark. The spike is not in
the repository. "Measured" means that the spike ran it on 2026-12-06 with the product's engine (DuckDB 2.0.1,
DuckLake 08089b16dc) and a DuckDB file as the catalog. The catalog for several processes is PostgreSQL 18.

## Principles

1. A call is the caller's SQL in one transaction, committed with an author and a reason. Only a DuckDB error fails
   it. The server does not reject data or metadata for being wrong: a violated rule or a failing check is reported.
   A call is committed when its transaction is committed. The work the server does after the call does not change
   that.
2. The server reads what DuckLake records and does not store it again: comments, views, the author, the reason and
   the time of each snapshot, and the snapshot that last changed each table and view.
3. Tables exist in one place: the schema of a source, where its files are loaded. Everything built on them is a
   view: a view of an output, a data quality check, and the row view that marks the rules each row violates. A
   view cannot be out of date. Its state is computed when it is queried.
4. No measurement is stored. The state of a table, a view or a check is computed when it is read, for the current
   snapshot or for an earlier one (`FROM <view> AT (VERSION => n)` uses the definition and the data of snapshot
   n; verified). The result of a call contains the current state of what the call changed. The server stores only
   what the lake does not show: the outcome of a load (the rows delivered, the lines of a file that its reader
   left out, the result of each check that reads a file, or the DuckDB error), and the fact that DuckDB rejected a
   row view, until DuckDB accepts it.
   The result of a check (the rows found or the DuckDB error) is computed when `gloss.checks` or `gloss.contract`
   is read, by a function compiled into the server (`gloss_check`). It reads the check in a transaction, at the
   snapshot of the read: as the view is while that snapshot is the current one, so that a check can read the
   contract or DuckDB's catalog, and with `AT (VERSION => n)` once a write has committed since. What the lake
   holds at a snapshot does not change, so the server keeps the result in memory under the check and the snapshot.
   A check that reads the contract or the catalog is computed from the server's model as it is at that moment: a
   read between the commit of a definition and the update of the model keeps a result of the model before it,
   until the next snapshot. The results are in an LRU cache of 10,000 entries, not in the lake (22 December). Nothing invalidates a result: a new
   snapshot is a new key, and the first read at it runs the checks again, side by side. The result of a write reads
   its checks through the same function, so a read after a load runs none. A read that selects no result runs no
   check. The function works on connections of its own, which the engine does not stop with the statement that
   called it: they are interrupted when the deadline of a call has passed since the function was called, and a
   check that was interrupted has no result. A check that reads the result of a check would ask for its own
   without end: it has an error as its result. A check whose result depends on the current time is current as of
   the first read at its snapshot; a query of the check view computes it now.
   **A check that reads a file is part of the outcome of a load** (22 December). A file has no snapshot: it can be
   replaced or removed while the lake stays as it is, and on the next snapshot the check would read another file or
   fail. The server runs such a check once after each successful load of its schema and records the result in
   `<schema>._gloss.result` with the snapshot of the load. `gloss.checks` and `gloss.contract` return that result
   while the load is the latest successful one of the schema and the check view has not been replaced since
   (`gloss._lib.checks_in`). A check that was written or replaced after the load, and a check in a schema that is
   never loaded, is computed when read, like every other check. Which checks read a file is not stated by anybody:
   DuckDB accepts such a check and cannot write its plan (`json_serialize_plan`), also where the file is read by
   a view below the check. The server asks for the plan of each check of a loaded schema after the load. A load
   with such a check makes one more snapshot and reads the file once more per check.

## What the server does for each event

| Event | What the server does after the call |
|---|---|
| A load is requested (`INSERT INTO <source>._gloss.load`, for example by a cron job) | Reads the files of the source into its tables. A delivery is `full`, `patch` or `append`: the table becomes the delivery, or the delivery is merged by the table's key, or it is inserted. A new column is added; a `full` delivery without a column of the table fails. If the load of one table fails, no table of that source changes. Then the server stores the outcome of the load. |
| An agent changes a build view of a source | Loads that table immediately from the current file, for a `full` or `patch` delivery. With `append` the next requested load reads through the changed view. |
| An agent or a person defines a rule or a key | Rewrites the row view (its text contains the values of the rule, so it can be read for an earlier snapshot) and returns the rows that violate the rule. |
| Rows of a table change (a load, an insert, a rebuild) | Returns the table's row count, the rows that violate each rule, the checks that read the table directly or through views, and each view of an output that depends on it, read completely: its row count or the DuckDB error. |
| A table is loaded | Runs every check of its schema and returns the results, also when no row changed: a check that reads the delivered file beside the table has no table whose rows changed (21 December, #364). The result of a check that reads a file is recorded with the load. |
| A check is created or replaced, or metadata is recorded on it | Runs that check and returns its result. |
| A view is replaced | The same as for changed rows: the rows that violate its rules, and the checks that read it. |
| Another view is created, or a table or view is dropped | Reads no data. Returns each dependent view that DuckDB no longer accepts. |
| A table or view is created, replaced or commented on, or the comment of a schema is written | Returns the terms its contract does not state yet, by name (`not_stated`): for the table or view itself and for its columns. A later load and changed rows return none (22 December, #355). |
| Any other metadata is recorded | Reads no data for the result. |
| A source or an output is created or dropped (`CREATE SCHEMA <name>`, `DROP SCHEMA <name> CASCADE`) | Inside the call, right after DuckDB created the schema: adds `<name>._gloss` with its tables. A dropped schema takes its `_gloss` with it. |
| A view is created or replaced | Inside the call, right after DuckDB ran the statement: if the view's query can reference an object of the lake, the server binds the query once more on its own. This finds a name without a schema and a view that reads itself. After the commit the server reads the view into its model (its columns and the lineage of each). |
| A question or a decision is recorded | Reads no data. Returns a subject of a new question that names no object (`metadata_invalid`). |
| Somebody wants the current state | Queries the view: the output's view, the check, or the row view. |
| `gloss.checks` or `gloss.contract` is read | Runs each check of the schema that has no result at the current snapshot and keeps the results in memory. A check that reads a file has the result recorded with the latest load. |

**After a call the server builds one plan from what the call changed, and runs it once.** DuckLake's record of the
call's snapshot names the tables and views that were created, dropped, redefined or received rows. Together with
the server's dependency model this gives the sources and outputs the call affects: those it changed and those of
the dependent views. Their metadata is read once, each schema by name. From this the server derives:

- The tables to load, ordered so that a table is loaded after the tables its build view reads. A table of a source
  is loaded when a load was requested or when its build view was created or its text changed. A table of an output
  is loaded when its build view was created or reads something the call affected. A view that has metadata and no
  table yet counts as created.
- The row views to write: for each table that has none, or whose rules now produce another text.

The tables are written in one transaction and the row views in a second. A DuckDB error ends a transaction. So
when DuckDB rejects a step, the steps before it run once more and are committed, and the work continues after the
rejected step: a step runs at most twice. With a rejected table, the other tables of its source or output are not
committed either. Everything that was rejected is stored in one snapshot at the end, each as the result of that
object, with the DuckDB error. A rejected row view is tried again after each call that affects its source or
output. When DuckDB accepts it, that is stored as its outcome.

Nothing looks for work that a call did not cause: there is no record of runs and no pass that checks whether
something is current. The metadata of a source that the call does not affect is not read.

**The result contains the state of what the call changed, and nothing else** (see the table above). Before this
design, metadata recorded on a column of an output ran 15 checks, 2.4 s of 3.1 s, and reported nothing that could
have changed. Now it reads no data (see "Measured").

## The layout of the lake

| Schema | Contains | Files in storage |
|---|---|---|
| `<source>` (top level, for example `erp`) | the tables its files are loaded into | `erp/<table>/…` |
| `<source>._build` | the views that load those tables | none |
| `<source>._checks` | its data quality checks | none |
| `<schema>._rows` | written by the server: the row view of each table, and of each view of an output that has a rule, under the name of the table | none |
| `<output>` (top level, for example `planning`) | its views: what the consumer requested; later a table | none; later `planning/<table>/…` |
| `<output>._build`, `<output>._checks` | intermediate views; its checks | none |
| `<source>._gloss`, `<output>._gloss` | glossdb's metadata about this one source or output: the metadata recorded on the schema, its loads, the questions about it with their decisions and remarks, and the results of the server's work for it (results, and the lines of a file a load left out). 7 tables, created by the server in the call that creates the schema | a directory of its own under a generated id (small; inlined in the catalog by default) |
| `gloss` | what belongs to no source: the vocabulary (the metadata properties that can be recorded), the views and macros that agents and people query, and the table that lists them (`gloss.reads`). No stored object reads the metadata of every schema: a macro takes the schema as its argument (`gloss.contract('<schema>')`), and the server generates its own statements for the schemas a call affects. `gloss._lib` contains what the server's statements and the generated row views call (names, the logic of the rules), separate from what agents call | `gloss/…` (small; inlined in the catalog by default) |

One rule follows from DuckLake: **a loaded table belongs in a top-level schema.** DuckLake stores the files of a
top-level schema under the schema's name and the files of a nested schema under a generated id (seen in the
spike's catalog). Access control in DuckLake is the access control of the storage, by path. With the loaded tables
only at the top level, one source or output is one path, and glossdb's metadata about it has its own path. The
server does not reject a table in another place. The served text says where a table belongs.

DuckDB's catalog functions name a nested schema by its last part only, so `_build` of two sources looks the same
there. The server reads schemas and their parts from DuckLake's own tables (`gloss.schemas`, `gloss.objects`).

**How a lake is started.** On one machine, by its directory (`--workspace`). In a deployment, by one file of DuckDB
statements (`--init`; the container image uses `init.sql`). Whatever DuckDB can configure is configured in SQL, so
another store, secret or extension is one line in that file and needs no code in the server. Each `${NAME}` in the
file is an environment variable. The server inserts it as a SQL string before DuckDB reads the file
(`crates/engine/src/start.rs`), because DuckDB accepts no prepared-statement parameter in `CREATE SECRET` or
`ATTACH`, and a secret must not be stored in a DuckDB variable. The file attaches the lake and then restricts
DuckDB to the locations it names, as DuckDB's guide "Securing DuckDB" prescribes. The file of certificate
authorities is one of these locations, because a restricted DuckDB cannot verify an HTTPS connection without it. A
caller can see that a secret exists, but not its value.

### Column lineage

**Column lineage is read from DuckDB's query plan.** `json_serialize_plan` returns the plan of a query as DuckDB
bound it, before optimisation: every name is resolved, stars and macros are expanded, and an expression refers to
a column by its position in the operator below. The server traverses the plan from the top to the tables
(`crates/core/src/plan.rs`). For each column it collects the columns its value is computed from. For the query it
collects the columns that determine which rows it returns. The `ORDER BY` columns are among them, because a
`LIMIT` in a dependent view takes its rows in that order. The plan text is read as a stream, and for an expression
only the positions it refers to are kept.

A plan on the lake itself would expand every view down to its tables: up to 70 MB for a lake of 350 views. So each
view is planned over **placeholder tables**: `gloss_shape` is an in-memory database that contains every table and
view of the lake as an empty table with the same columns, and every macro. In it a view is a table, so the plan
ends at the objects that the view's text references. The database is attached with `HIDDEN`, so DuckDB's catalog
functions do not list it. A placeholder table lacks the row metadata that DuckLake adds to each row
(`snapshot_id`): a view that references it is planned on the lake.

The views are planned in parallel, each on one of several connections, on threads with a stack large enough for a
deep plan.

Verification on 45 lakes (16 December 2026): the step-by-step lineage, followed to the tables, was compared with
the full plan of each view on the lake. The value sources are the same for 20,571 of 20,575 columns of 1,342
views, and the row-determining columns are the same for all. The four differing columns come from constants in a
view of their own: the server names that view, and the full plan has no name for it. This comparison traverses
both plans with the same code, so it cannot show an error in the traversal. A second test can: it changes the
values of a column, and where the rows of a view change, the column must be in the view's lineage. In 22,000 trials
on the lakes and, on 17 December, in 170,000 trials on 1,200 generated queries (60 query forms, each read by 10
others, as a view and as a subquery), no column was missing.

Limitations:

- DuckDB cannot serialize the plan of a query that reads a file. Lineage therefore ends at the build view that
  reads the file (#326), and a view that reads a file and a table has the basis `not read`.
- A correlated aggregate subquery, `(SELECT max(r) FROM d WHERE d.k = t.k)`, is a join in the plan. `t.k` is then
  among the row-determining columns and not among the value sources.

polyglot-sql parsed the views' texts from 9 to 16 December 2026. It was removed because it resolves names and stars
on its own, separately from DuckDB: macro calls had to be expanded first, 77 of 2,076 views contained a construct
it did not follow, and it needed threads with 256 MiB of stack.

`gloss.column_lineage('<schema>', '<view>')` follows the columns of a view back to the columns of tables, through
all views between them and across schemas. It returns value sources and row-determining columns separately.
`gloss.column_impact('<schema>', '<table>', '<column>')` is the same in the other direction. Both are recursive
queries over the column edges of the model, restricted to the objects on the path (`gloss._lib.walk` returns
these).

### Metadata and the dependency graph

**Metadata tables exist for each schema that exists.** A statement whose plan is `CREATE SCHEMA <name>` gets
`<name>._gloss` and its tables right after DuckDB ran it, in the caller's transaction, so the following statements
can write to them. A schema gets its metadata tables in no other way.

**A query on the metadata names its schema first.** The macros that read it (`gloss.contract`, `gloss.checks`,
`gloss.questions`, `gloss.results`, `gloss.broken_views`) are in `gloss`, each with one definition, and take the
source or output as an argument. A metadata table is queried like any other table, `<schema>._gloss.<table>`.
Where the schema is a value, the macro uses DuckDB's `query(...)` (`gloss._lib.rows`). After a call the server
reads the metadata of the affected schemas with one generated statement that names each of them.

**The dependency graph: a node is a name and a kind, and an edge follows from one text.** A node is a location,
`<schema>.<part>.<name>`, and one of three kinds: table or view, table macro, scalar macro. These are DuckDB's
three namespaces. The id of an object in DuckLake identifies one version of it and changes with every
replacement, so the graph does not use it. An edge goes from the dependent object to the object it depends on:

| Object | Relationship | Depends on | Derived from |
|---|---|---|---|
| a view | `reads` | a table, a view, a macro | the text of the view |
| a view | `reads` | a table, a view | DuckDB's plan of the view, where it scans an object that no path of text edges reaches: a table named in a string (`query_table('…')`, `query('…')`) |
| a macro | `reads` | a table, a view, a macro | the text of the macro, in each of its overloads |
| a table | `filled by` | a view | the latest comment on the view, its property `table` |

An edge from a text or a comment is derived from that text or comment alone, so it does not change when another
object is created or dropped. A name that no object has is a node that does not exist: dropped, or not loaded yet.
This holds because texts contain schema-qualified names.

An edge from the plan makes the graph agree with the column lineage, which has always followed a table named in a
string (22 December, #367). A macro is expanded in the plan, so the plan also scans the tables a macro reads. Such a
scan adds no edge: the path through the macro exists and keeps its length. A view that calls two nested macros to
read a table is three steps from it in the graph and one step in the column lineage. A view that DuckDB no longer
binds has no plan. It keeps the edges its last plan gave until it is replaced, so that it is read again when the
dropped table is back.

DuckDB resolves a name without a schema each time the view runs: first in the schema of the view, then in `main`;
inside a macro, in the schema of the view that calls it. No DuckDB setting turns this off (`search_path` only adds
schemas). Therefore the server binds a view's query once more on its own, right after the `CREATE VIEW`, outside
the schema of the view. DuckDB then does not find a name without a schema, and its error is returned with the
schema-qualified name (`Did you mean "s.t"?`). The server skips this bind where the parser shows no table and only
DuckDB's own functions, because binding a view over a file opens the file again. The same bind rejects a view that
is replaced by one that reads itself, which DuckLake accepts. For a macro, the server looks up the names itself.
A macro must not have the name of a DuckDB function, because it would replace that function in the views of the
same schema.

What remains: a table in `main` is found without its schema, which nothing in glossdb uses; a macro whose text
cannot be bound without its arguments is only checked when a view calls it; and a table named in a string has no
edge where DuckDB writes no plan: in a view that also reads a file (`json_serialize_plan` cannot serialize a file
scan), and after a restart while the table is missing. The server's own macros are not in the graph.

Considered and not used (16 December 2026): a graph library in Rust (petgraph: a traversal under 1 ms where SQL
takes 2 to 5 ms of a call of about 120 ms, at the price of a second copy whose results go back into SQL), and a
loadable extension.

**The server's model: what DuckLake does not record, kept in memory.** `gloss_model` is an in-memory database
attached to DuckDB and visible to every connection. It contains the names of DuckDB's functions and these tables
keyed by node:

- `reads`: the `reads` edges described above, each with its `evidence` (`text` or `plan`).
- `target`: for each build view the table it fills, from the latest comment on the view. The plan of a load, the
  key a table has from its build view and the result of a load in the contract read this one mapping.
  `gloss_model.edge` is a view over `reads` and `target`: the graph. `gloss._lib.walk` follows it in either
  direction from several starting points and returns the shortest distance to each object; `gloss.upstream`,
  `gloss.downstream`, the column lineage and the order of a load use it.
- `column`: the columns of each view with their types, as DuckDB binds the view.
- `column_edge`: for each column of a view, the columns its value is computed from, and the row-determining
  columns, with `*` for each table or view whose rows the view reads. A view whose plan could not be followed has
  one row with the reason (`not read`).
- `gone`: the columns that a view references and a table no longer has.

A column of a table that the server loads corresponds to the column of the same name in its build view. This
follows from these tables and is not stored. A column's lineage ends at a table that nothing in the lake loads, or
at the view itself where the view computes the column from constants or reads nothing of the lake (a file). A view
without a plan has a row that gives the reason, with the DuckDB error.

Nothing that DuckLake records is copied: objects, the columns of a table, comments, authors and reasons are joined
in from DuckLake. The model describes the current snapshot only and is rebuilt at every start. Nothing of it is
written to the lake. DuckLake records when definitions changed (`schema_version` of a snapshot increases with every
change to a table, view, schema or comment, and not with rows) and what changed (`begin_snapshot`,
`end_snapshot`). The server fills the model when it opens the lake and updates it after each commit of a writing
call (the caller's transaction, the tables, the row views) before it continues. It parses the texts of the new
objects. It asks DuckDB again about each view that is new or depends on a changed definition, by name: first for
its columns, which become its placeholder table, then for its plan. The model is written in a transaction of its
own, because DuckDB allows one transaction to write to one database.

**The model is a cache that stands at one snapshot, and a reading call is of that snapshot** (22 December). A write
commits to the lake first and updates the model after, about 25 ms later on a lake with 400 views. A read does not
wait for the update. A reading call takes the snapshot the model stands at once, when its transaction starts, into
the variable `read_at` of its connection. This is how a database with snapshots serves a read: the snapshot is
fixed at the start and every part of the read uses it. The server's views read DuckLake's record of the schemas,
tables, views, macros, columns and comments as of that snapshot (`gloss._lib.as_of`, `gloss._lib.began`), and
`gloss.checks` and `gloss.contract` ask for each check at the newest snapshot that has those definitions
(`gloss._lib.snapshot`). So a read returns the state before the write or the state after it, never a new view
without its columns, a dropped check with an error, or a metadata entry the model does not have yet. A snapshot
that changes only rows changes no definition, so the model stays where it is and the read is of the current
snapshot. `getvariable` is a constant when DuckDB binds a statement, so the views cost what they cost with
`end_snapshot IS NULL`. A view of the server that reads a catalog table of DuckLake follows this rule.

Without the variable the records are the current ones: in a writing call, whose answer is computed after its own
update of the model, and in the server's work. Updating the model before the commit was considered: inside the open
transaction DuckLake's catalog tables do not show the change and the snapshot has no id yet, so the model could not
be computed there.

**A view that references a dropped column is found by trial.** The server puts the columns that tables no longer
have back into the placeholder tables, all except one. A view that DuckDB then rejects references that one
column. `gloss.broken_views` reads the result from the model. It lists the views that reference the column, not
the views that depend on them.

**One traversal per change.** `gloss._lib.reached` starts at the objects a call changed. It always follows `reads`
edges, and follows `filled by` edges where rows changed and the tables still have to be loaded. It returns the
views whose columns must be read again, the tables to load, and what to read for the result. A table is loaded
after all the loaded tables it depends on (`gloss._lib.walk`).

**The views and macros form five layers, and each reads only the layers before it.**

1. Names: `gloss.schemas`, `gloss.objects`, `gloss.columns` (never queries DuckDB's catalog functions).
2. Questions and metadata: `gloss.questions`, the subjects of each question (`gloss._lib.subjects`),
   `gloss._lib.facts(schema)`.
3. The graph: `gloss.upstream`, `gloss.downstream`, `gloss.column_lineage`, `gloss.column_impact`.
4. State: `gloss.checks`, `gloss.results`, `gloss.broken_views`.
5. The data contract: `gloss.contract`. It returns one row for the schema, one per table and view, and one per
   column on which a term is stated or about which a question is asked; the row of a table or view lists its
   other columns with their types (`columns_not_stated`). The row of the schema names the schemas it reads
   (`upstream`): a question that is open on a source is in the contract of the source (21 December, #365). The
   row holds its metadata entries as one JSON object of terms, each with its basis, including the terms that are
   not defined yet (`gloss._lib.not_stated`); a reference to each question about it, with who asked and who
   answered (`gloss.questions` has the text and the answer, 22 December, #361); the latest load of a table
   (`gloss.results`) and the result of each check (`gloss._lib.checks_in`); and the snapshot that recorded the terms, which is one comment per row.

From the second layer on, each takes its schema as an argument. The graph does not read the metadata: the edges of
a row view come from its text, as for any view.

## Components

| Component | Provided by DuckDB and DuckLake | Added by glossdb |
|---|---|---|
| The call: a write with an author and a reason, or a read in a read-only transaction. Agents send both through one MCP tool, `sql`; a call with a `reason` may write | DuckDB transaction, `set_commit_message(author, reason)`; `BEGIN TRANSACTION READ ONLY` | 4 statements; 1 statement |
| Metadata entries (`fact`), current and historical, with author and reason | `ducklake_tag`, `ducklake_column_tag`, `ducklake_view_column_tag`; `json_each` | `gloss._lib.facts('<schema>')`, one definition, returned as the terms of `gloss.contract('<schema>')` |
| Per source and output: schema comment, question, remark, decision, load request, result, rejected line. For the lake: the vocabulary and the list of views and macros | DuckDB's plan of a statement, to detect that a schema is created | 7 tables per schema and the empty part `_rows`; 2 tables in `gloss`; written by inserts |
| **Names in a view**: each object of the lake is schema-qualified | DuckDB, which binds the view's query once more on its own, inside the caller's transaction | one fixed sentence below the DuckDB error |
| The semantic model: what a table and a column are (`grain`, `role`, `fact_type`, `additivity`, `unit`, `hierarchy`, `validity`, `codes`, `empty_means`, `derivation`, `classification`) | metadata entries; their names and JSON types in `gloss.vocabulary` | the terms of `gloss.contract('<schema>')` without a value: the properties that are not defined yet for the tables of a source and the columns a view references, and for the views of an output |
| Rule on a column (`required`, `allowed_values`, `minimum`, `maximum`, `pattern`, `references`; may reference another column of the row) | JSON in the comment of the column; macros. `leave_out` next to them names the rules (on the table: the key) whose violating rows an output leaves out. Without it a rule marks its rows and passes them on | 1 generated view per table: each row with the rules it violates (`violations`) and the subset that leaves it out (`left_out`) |
| **The dependency graph, by object and by column**, and the columns of views | DuckDB's parser (`json_serialize_sql`) over the text of each view and macro, once; `DESCRIBE` of each view; `json_serialize_plan` over the placeholder tables for column lineage; DuckLake's record of what was created and dropped | `gloss_model.reads`, `gloss_model.target`, `gloss_model.column`, `gloss_model.column_edge`, `gloss_model.gone` and the placeholder tables, in memory; the plan traversal in Rust; `gloss.upstream`, `gloss.downstream`, `gloss.column_lineage`, `gloss.column_impact` |
| What a load changed | DuckLake's change feed (`ducklake_table_changes`) | `load_changed` in the result, `gloss.load_change` |
| What the server does after a call | `snapshots().changes` of the call's snapshot, the graph, the metadata of the affected schemas | `plan/*.sql`: one plan, run once |
| Queries for people and agents: the state of checks, what changed, the state of a contract | | views and macros |

Every question about dependencies is a recursive query over `gloss_model.edge`: what a contract depends on, what a
change to a table affects, and in which order to load tables.

Size of the spike: 375 lines of SQL in 18 files, and 251 lines of Rust for the call and the loop.

## Measured

- The scenario test: 18 scenarios, the two expected DuckDB errors, all three schemas current at the end, and the
  change feed shows exactly the rows a delivery changed. A comment on a source no longer reads its file (81
  snapshots instead of 87).
- Following the edges completely on 10,000 objects in 10 layers: 316 ms for 9 million pairs. A query on the result:
  1 ms.
- The latency of reads and writes on a lake of 363 views, before and after the server kept a model:
  `docs/telemetry.md`.
- The scenario test: a failing check that is added appears in the result of that call; a dropped column makes the
  check that references it fail in the result of the call that dropped it; a check queried for the current
  snapshot and for the snapshot before a load returns 0 and 1 rows. The stored results have 24 rows at the end
  (about 800 before).
- State at query time, 20 million rows per table, local disk: the rows and two rules of a source table, 35 ms; a
  view of an output that joins two such tables, with one rule and two checks, 232 ms; one of its checks, 4 ms;
  `SUMMARIZE` of one table, 233 ms.
- An output kept as a view, with a rule on one of its columns: it follows a stricter rule of its source
  immediately, and it is counted and summarised like a table.
- A delivery with a new column: the table of the source gets the column in the same snapshot as the rows (the
  build view reads the file without a column list). The column appears in the changes of the snapshot and in the
  summary of the table. The view of the output runs again and is unchanged.
- A comment on a column of a view is accepted and its history is kept (`ducklake_view_column_tag`).

## By design: fail fast and visibly

1. **A view that reads a dropped or renamed column fails with the DuckDB error** for everyone who queries it. This
   is how a broken output shows. The call that dropped the column gets every dependent view back as broken,
   without reading a row (scenario 8), and `gloss.broken_views('<schema>')` lists these views with the author and
   the reason of the call that dropped the column.
2. **A `patch` is not applied if its delivery repeats the key or if the table has no key**: the load cannot
   determine which row it changes. DuckDB removed the check for a repeated key from `MERGE` in 2.0.1 on purpose,
   for speed (duckdb/duckdb#28701: "trades correctness for performance"; a proper fix is planned for 2.1; our
   report is #29861). Until then one generated statement before the `MERGE` raises the error. A `full` delivery
   reads no key: the table becomes the delivery by the difference of whole rows, and a repeated key is a rule that
   the row view marks (18 December).

   **A delivery is loaded as a whole.** If the load of one table fails, no table of that source or output changes,
   and the outcome of each table is stored.

   **A value that does not fit the type of its column fails the load in the same way**: DuckDB would round it
   silently.

   **A `full` delivery without a column that the table has fails the load** (21 December, #352): the rows that stay
   would keep the values of the delivery before, and nothing would say so. The error names the columns.

   **A key that names a column the table does not have** (new, renamed or misspelled) is DuckDB's own error on the
   `MERGE`. A new column of a delivery is added to the table, but a new key column is not, because no existing row
   has a value for it. The table stays unchanged, and the reason is the outcome of the load.
3. **A build view that lists its columns does not see a new column of its file.** This is what the agent wrote.
4. **A case that is not designed gets the DuckDB error or a failing result**, with no special handling.

## Open

1. **A call that changes rows of a table runs every check that reads it**, directly or through views. On the lake
   with six systems, an insert into one source table runs 20 checks, 2.9 s of the call. Not examined: whether a
   check should run only if it depends on the columns that changed.
2. The call in the benchmark is slower on 100 tables than on 1,000. Not examined.

## Evaluated and not used

- **Graph queries (SQL/PGQ, community extension `duckpgq`)**: it installs on 2.0.1, but its syntax (`CREATE
  PROPERTY GRAPH`, `MATCH`) is not parsed there (verified). It is also not stock DuckDB.
- **SPARQL in memory (a Rust library)**: not run. All questions have the form "what is reachable from here". One
  recursive query answers them, and the result must be joined with runs, results and metadata, which are in the
  lake.
- **Triggers and materialized views**: `CREATE TRIGGER` is rejected on DuckLake tables, and `CREATE MATERIALIZED
  VIEW` is a syntax error (verified on 2.0.1).

## Backlog

Known gaps and ideas are the GitHub issues under the milestone `v0.4.0`: one list for all documents. What a caller
receives is documented in `docs/errors.md`, logs and traces in `docs/telemetry.md`.

## Decisions of the project lead (binding)

1. PostgreSQL 18 as the catalog for several processes; a DuckDB file for one user. One process is one DuckDB
   instance on the shared lake. One error enum. For now one user and one process: no queue, lock or retry logic of
   our own; the DuckDB error is returned. One write runs at a time, from the snapshot it starts from to its result; reads run beside it (21 December).
2. No extension, no branching, no facade in front of DuckDB's connections. SQL is kept in its own files. A step is
   one set-based statement. Temporary tables have a fixed prefix.
3. The server does not reject data or metadata for being wrong. Checks fail, and the business decides. Two things
   are rejected (16 December): a view or a macro that references a table, view or macro of the lake without its
   schema, where the DuckDB error is returned; and a macro with the name of a DuckDB function. The rule of 10
   December, that a `CREATE` is accepted only if the server can read it, has no remaining case, because the server
   reads DuckDB's own plan. A repeated key is reported and fails no load. Only a `patch` whose delivery repeats
   the key cannot be applied (18 December; before, every load failed on it).
4. What DuckLake records is read from DuckLake. Metadata is attached by object name. A caller passes a name as a
   DuckDB list or struct; the server parses nothing. DuckLake records the columns of a table and not those of a
   view. The columns of a view are read from DuckDB's catalog (`duckdb_columns()`), as DuckDB binds the view,
   queried by name when the view or an object it depends on was defined, and kept in memory until the next such
   change (10 December). The metadata of a column ends when the column is dropped.
5. A source declares its delivery mode: `full`, `patch` or `append`. The key is the declared identity of a row.
   Deliveries arrive in batches. A source is read only when a load is requested. An output declares its required
   freshness.
6. An output is a schema of views. Tables are where sources are loaded. A source and an output each have an
   owner, who is a person, and a data contract. A data contract is the schema together with what a consumer needs
   to use it correctly: metadata, rules, data quality checks and questions. The contract of a source describes the
   data as it is delivered. The contract of an output exposes the cleaned or aggregated data that a consumer
   requested, and it is the basis for the reports and analyses built on it. The owner can mark a contract as
   `active` (`status`, counted only when a person wrote it); this is not what defines a contract (18 December).
   State is computed at query time, and no measurement is stored. A rule applies to the rows of one table. The
   contract is one query, `gloss.contract('<schema>')`, with one row per table, view and described column (one row per term
   until 21 December: a contract of 16,000 to 118,000 characters did not fit a result of 45,000, #361; a column
   without metadata has no row of its own since then: in the evaluation of that day 88% of the rows of sources
   were such columns).
   `gloss.facts`, `gloss.unspecified`
   and the counts of a contract were removed. An output records the request as the consumer gave it
   (`specification`). The answer of a person decides the term that its question names in `subjects`, and no other
   term: a metadata entry no longer names a decision (18 December).
7. The served text tells an agent to run the query of a check before it adds the check. OpenTelemetry for logs and
   traces.
8. Access control is designed later as a whole; no partial step now. Actor identities are not part of access
   control and are ordinary work.
9. Agents reach the lake through one MCP tool, `sql`. Whether a caller may read or write is a matter of access
   control, not of the tool's name. The server instructions describe the lake and are not a procedure. A skill is
   started by the user (18 December).
10. The architecture has two layers. Data intelligence builds the data contracts. Business intelligence uses them:
    reports, charts and answers to business questions, built on the contracts. The second layer is built after
    the contracts work (18 December).
