# glossdb

The data backend for agents whose work has to be auditable: an MCP server in Rust in front of a DuckLake.
An agent writes the DuckDB SQL it knows; glossdb makes each change carry who and why, each assumption a
stated fact, and says after each change what it did to the data. `README.md` says what it does.
`ARCHITECTURE.md` says how it is built, what was measured and what the lead decided; read it before a design.

## How we work

Claude designs, we discuss, Claude implements.

- **The design** is a page in `.claude/plans/plan.md`: the use and who has it; what the engine, the lake, a
  library we have or the trade's standard already gives (its documentation first, then run on the pinned
  engine); the ways to do it compared, building nothing among them; the one Claude recommends and why; what
  it deletes. Product code starts when the lead has agreed.
- **In the discussion** a question gets an answer, and a remark goes back to the design, not to the line.
- **The implementation** is what was agreed. What turns out different goes back to the discussion. A fix
  that changes no interface, nothing stored and no decision is done directly.
- **Done** is the use working on a running server, walked as an agent or a person uses it; passing tests do
  not show that. Then, once, on the finished step: the checks CI runs, the cost of the calls it touches before
  and after on a lake of a few hundred views, and the second reader (`.claude/skills/second-reader`).
- **The hand-over:** the use, what was removed, the cost, what does not work, and first of all any place
  that differs from what was agreed.

The lead decides the architecture, the dependencies, pushes and deploys. Claude decides the implementation
inside it and the data engineering the product carries, and commits locally.

## The code stays small

- A change is judged by the use it serves, what it deletes and what it costs. Simpler means less code for the
  same uses: before a read, a check or a function goes, list what it gave and put the list to the lead.
- **No dead code, no backward compatibility.** We are pre-alpha: no deployments, no existing lakes. What a
  change replaces goes in the same change, from the code, the tests, the image and the documents.
- **One way of doing a thing.** No second flag, file or format beside the first.
- **No code is kept, written or bent for a test.** The tests of what changes are deleted first. A few new ones
  come last, from the behaviour: rows, values, a snapshot's author, a code; not wording.
- A change that mostly adds is a sign that the design is missing.

## The design's rules

1. Nothing wrong with the data or with what was stated is refused: it shows red. Only the engine's error stops
   a call, and two rules: a view or macro names what it reads of the lake with its schema, and a macro has
   no name of an engine function (16 December); a result that is too big is not sent (17 December).
2. No measurement is stored. State is computed when read, now or `AT (VERSION => n)`. Stored is the outcome of a load.
3. What DuckLake knows is read from DuckLake. What a statement is, reads and writes comes from the engine's parser and
   plan and the lake's record, not from rules on its text.
4. Stock DuckDB and DuckLake: no loadable extension of ours, no SQL dialect. What SQL cannot do is a function
   compiled into the server.
5. One user, one process: no queue, lock or retry of ours. Where a case is not designed, the engine's error stands.

Access control comes later as a design of its own; until then no partial step towards it. The roles are there,
and how they work is ordinary work.

SQL is several simple set-based statements, not one that does everything.

## What agents read

The skills, the kits, `crates/server/src/instructions.md` and `reference.md` are the product as much as the code.

- An agent brings the trade. A line stays if it names a place, a statement or an answer of ours.
- Nothing in them comes from a test case. A miss in a run shows a frame that is missing, and that gets written.
- No business meaning in the core and its tests: placeholders (`<schema>.<table>.<column>`). What a line of
  business knows is a kit under `kits/`, text and statements for a company whose data team is the CFO and the
  controllers; it decides nothing for the owner.
- Evaluation is not run, built or changed from this repository.
- `docs/errors.md` is what a caller receives and `docs/telemetry.md` the logs: both change with the code.

Everything a person or an agent reads is in plain language and names the mechanism as it is.

## Where the engine surprises (run on DuckDB 2.0.1, DuckLake 1.1)

- `duckdb_columns()` and `information_schema.columns` bind every view, about 1 ms each, unless a condition names
  the views by value or macro parameter. A join, a subquery or a row comparison does not count as naming.
- `AT (VERSION => n)` takes a literal, a variable, a prepared parameter or an expression of these, not a macro's
  parameter; a macro goes through `query(...)`. An alias comes before `AT`. `query_table` takes no `AT`.
- `CREATE OR REPLACE` makes an object without its comments; our facts are read by name, so they stay. The same
  text again makes no snapshot.
- A read-only transaction allows temporary tables, and does not stop `ducklake_set_option`.
- Every row has `snapshot_id`, without a column for it.
- Two inserts into one table never conflict; two changes of one row do, at commit. `DatabaseTransaction` is that
  conflict, and also "no transaction is active".
- A lambda is `lambda v: ...` and takes no subquery.
- `json_serialize_plan` has no plan of a query over a file, and `json_deserialize_sql` takes no tree deeper than 256.
  An error of either inside a transaction ends it; an answer with `"error": true` does not.
- `ATTACH ... (HIDDEN)` keeps a database out of `duckdb_tables()` and `information_schema`; its name still works.
- On macOS `CREATE VIEW` of a sum of 900 terms ends the process: DuckLake calls itself on a thread of 512 KiB.
- Not there: user-defined types, primary and foreign keys, `CHECK`, roles, triggers, materialized views.
