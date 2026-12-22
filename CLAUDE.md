# glossdb

glossdb is a data backend for AI agents whose work must be auditable. It is an MCP server written in Rust on top
of a DuckLake (DuckDB 2.0.1, DuckLake 1.1). Agents send plain DuckDB SQL. The server records who made each change
and why, keeps metadata and data quality checks next to the data, and reports after every write how the change
affected the data.

- `README.md`: what the product does.
- `ARCHITECTURE.md`: how it is built, what was measured, and the decisions of the project lead. Read it before
  you design anything.
- `.claude/plans/plan.md`: the current design and the backlog. It is local and not in git.

## Writing

Write standard technical English, the way the DuckDB and dbt documentation is written. This applies to replies,
designs, commit messages, code comments, documentation, and every text the server sends to an agent.

- Use the terms data engineers already use: data contract, data quality check, review, reviewer, sub-agent,
  metadata, lineage, primary key, schema, snapshot, audit trail, load, write access. If a thing has a name, use it.
  An invented word or phrase is a defect.
- Name who does what: "the reviewer agent may write checks", not "whoever looks may write".
- Do not turn everyday verbs into nouns or states. Write "a review", "the current state", "the loaded rows",
  "the check fails", not "a look", "what stands", "what came", "it shows red".
- One statement per sentence. If a sentence must be read twice, rewrite it.
- Product names (`source`, `output`, `owner`, `contract`, `check`, `fact`, `question`, `decision`) are names of
  objects in the lake. Use them for those objects only, and say what they are in industry terms the first time:
  a `fact` is a metadata entry, an `output` is a schema of views built for a consumer.
- Commit messages: an imperative subject under 72 characters ("Load full deliveries by whole rows"). Details go
  in the body.

## How we work

The project lead decides the architecture, the dependencies, pushes and deployments. Claude decides the
implementation and the data engineering inside that architecture, and commits locally.

1. **Design.** Write the design as one page in `.claude/plans/plan.md`: the use case and who has it; what DuckDB,
   DuckLake, an existing dependency or common industry practice already provides (read the documentation, then
   verify on the pinned engine); the options compared, including doing nothing; the recommended option with the
   reason; what the change deletes. Start product code after the lead agrees.
2. **Discussion.** Read every link the lead shares before you reply. Answer a question with an answer. Treat a
   remark as input to the design, not as a request to patch one line.
3. **Implementation.** Build what was agreed. If something turns out different, go back to the discussion. A fix
   that changes no interface, no stored data and no decision needs no discussion.
4. **Verification.** A change is done when the use case works end to end on a running server, called the way an
   agent or a person calls it. Passing tests do not show that. Then run once on the finished change: the checks
   CI runs, the latency of the affected calls before and after on a lake with a few hundred views, and the design
   review (`.claude/skills/design-review`).
5. **Report.** Start with anything that differs from what was agreed. Then: the use case, what was removed, the
   measured latency, and what does not work. Check a claim before you report it.

## Keep the code small

The project is pre-alpha: there are no deployments and no existing lakes.

- Judge a change by the use case it serves, what it deletes and what it costs. "Simpler" means less code for the
  same use cases. Before you remove a query, a check or a function, list what it provided and show the list to the
  lead.
- No dead code and no backward compatibility. Whatever a change replaces is deleted in the same change: code,
  tests, the container image, documentation.
- One way to do each thing: no second flag, file or format for the same purpose.
- Do not keep, write or bend product code for a test. Delete the tests of the code you change first. Add a few
  new tests last. A test asserts behaviour (rows, values, the author of a snapshot, an error code), not wording.
- A change that mostly adds code usually means the design is missing.

## Design rules

1. The server does not reject data or metadata for being wrong. A broken rule or a failing check is reported,
   never blocked. A call fails only on a DuckDB error or on one of three server rules: a view or macro must
   schema-qualify the lake objects it reads; a macro must not have the name of a DuckDB function; a result that
   is too large is not returned.
2. No measurement is stored. State is computed at query time, for the current snapshot or with
   `AT (VERSION => n)`. The only stored result is the outcome of a load.
3. Read from DuckLake whatever DuckLake already records. Determine what a statement is, reads and writes from
   DuckDB's parser and query plan and from the DuckLake catalog, not from pattern matching on the SQL text.
4. Stock DuckDB and DuckLake: no loadable extension of our own and no SQL dialect. Anything SQL cannot do is a
   function compiled into the server.
5. One user, one process: no queue, lock or retry logic of our own. Where a case is not designed, the DuckDB
   error is returned as it is.

Access control will be designed later as a whole. Until then, take no partial step towards it. Actor identities
(`agent:<name>`, `person:<name>`) exist already and are ordinary work.

Write SQL as several simple set-based statements, not as one statement that does everything.

## Text the server sends to agents

`crates/server/src/instructions.md`, `crates/server/src/reference.md`, the tool descriptions in
`crates/server/src/mcp.rs`, `skills/` and `kits/` are part of the product.

- **`instructions.md` describes the lake. It is not a procedure.** It says what the lake is, who else works on
  it, what persists, and where to read the current state. Every session loads it, and Claude Code truncates it at
  4,096 characters, so check its length before you commit a change. A change to it is a design change that the
  lead agrees to.
- **Do not answer a failed evaluation run with a sentence.** When an agent misses something in a run, find the
  interface that should have told it at that moment: a tool result, an error message, a row of `gloss.contract`,
  a tool description. Fix that interface. The sentences added for #347, #348 and #353 made the text longer and
  did not make agents follow it.
- A step that must happen, such as a review by a second agent, cannot be enforced by text. Only the client's
  harness, a person, or the server's own interface can enforce it.
- How to call a tool belongs in the tool description and in `reference.md`. What to do next belongs in the tool
  result.
- Agents already know data engineering. Served text explains glossdb: its objects, statements and results.
- The core and its tests contain no business domain: use placeholders (`<schema>.<table>.<column>`). Domain
  knowledge lives in a kit under `kits/`: text and SQL for a company whose data team is the CFO and the
  controllers. A kit decides nothing for the data owner.
- Do not write served text to make one test case pass.
- The evaluation lives in another repository. Do not run, build or change it from here.
- `docs/errors.md` documents what a caller receives and `docs/telemetry.md` documents the logs. Update both with
  the code.

## DuckDB and DuckLake behaviour to know (verified on DuckDB 2.0.1, DuckLake 1.1)

- `duckdb_columns()` and `information_schema.columns` bind every view, about 1 ms per view, unless the `WHERE`
  clause selects the views by a literal value or a macro parameter. A join, a subquery or a row comparison does
  not avoid the full bind.
- `AT (VERSION => n)` accepts a literal, a variable, a prepared-statement parameter or an expression of these. It
  does not accept a macro parameter: inside a macro, use `query(...)`. A table alias goes before `AT`.
  `query_table` does not accept `AT`.
- `CREATE OR REPLACE` drops the comments of the object. glossdb looks up its metadata by object name, so the
  metadata survives. Running the same DDL text again creates no snapshot.
- A read-only transaction still allows temporary tables and `ducklake_set_option`.
- Every row has a `snapshot_id` that can be selected, although the table has no such column.
- Two concurrent inserts into one table never conflict. Two concurrent changes to one row conflict at commit. The
  error kind `DatabaseTransaction` is returned for that conflict and also for "no transaction is active".
- Lambda syntax is `lambda v: ...`. A lambda body cannot contain a subquery.
- `j->'k' IS NOT NULL` is a binder error: `->` binds weaker than `IS`. Write `(j->'k') IS NOT NULL` or end the path
  with `->>`. `json_group_object` is a macro and takes no `ORDER BY`: use `to_json(map_from_entries(list(... ORDER BY ...)))`.
- `CREATE MACRO ... AS TABLE` binds its body: a table it names must exist with its columns when the macro is created.
  A table macro takes no table as an argument. A subquery passed as an argument is expanded inside the macro, where
  the macro's own CTE names are resolved first.
- `json_serialize_plan` cannot serialize a query that reads a file. `json_deserialize_sql` rejects a tree deeper
  than 256 levels. If either raises an error inside a transaction, the transaction is aborted; a result with
  `"error": true` does not abort it.
- `ATTACH ... (HIDDEN)` hides a database from `duckdb_tables()` and `information_schema`. Queries can still
  reference it by name.
- On macOS, `CREATE VIEW` with a sum of about 900 terms crashes the process: DuckLake recurses on a thread with a
  512 KiB stack.
- A function compiled into the server (`Session::function`) runs inside the statement that calls it. A query it
  runs on another connection is not interrupted with that statement. An internal error returned from it makes
  DuckDB invalidate the database for every connection: return an ordinary error.
- A table function, `AT (VERSION => n)` and `query()` do not accept a subquery as an argument; a scalar function
  does.
- `AT (VERSION => n)` on a view applies to everything the view reads. A view that reads another catalog (the
  server's in-memory model behind `gloss.contract`, `information_schema`) fails with "Catalog type does not
  support time travel". A transaction keeps the snapshot of the lake it started with, whatever commits beside it.
- rmcp runs a tool handler in a task of its own. When the client disconnects it cancels `context.ct`; it does not
  drop the handler.
- Not supported: user-defined types, primary and foreign keys, `CHECK` constraints, roles, triggers,
  materialized views.
