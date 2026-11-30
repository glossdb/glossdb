# glossdb: working rules

glossdb is the data backend for agents whose work has to be auditable.
It sits in front of a DuckLake. An agent writes the DuckDB SQL it
knows; glossdb makes each change carry who and why, each assumption a
stated fact a person can approve, knows what is in each column, and
says after each change what it did to the data.
`README.md` says what it does, `ARCHITECTURE.md` why it is built this
way; this file says how we work on it.

## What this repository holds

The product and nothing else: DuckDB and the lake behind one writer
(`crates/engine`), what a statement is and reads (`crates/plan`), the
ledger and the stages of a call (`crates/core`), the interfaces
(`crates/server`), the architecture (`ARCHITECTURE.md`), the page
served to agents (`crates/server/src/reference.md`), their tests, the
README, the licence and the CI workflow.

- **No business meaning anywhere.** As soon as a name has one, the
  product has a bias. The served page uses placeholders
  (`<schema>.<table>.<column>`). Tests use names without meaning (`s`,
  `t`, `a`, `n`, `p`).
- **No evaluation here.** Cases, runners, scorers and the briefings of
  test agents live in `../glossval`.
- **No vocabulary of ours.** Five properties are declared at the
  start, `table`, `key`, `load`, `check` and `measure`, because the
  server reads them. Every other property is declared by whoever uses
  the lake.
- **Domain-specific instructions are a feature to design** with the
  project lead, not an example to slip in.
- **Before a file goes in**, say in one sentence what it is and why the
  product needs it.

## The design

`ARCHITECTURE.md` holds it, with what was measured. In short:

1. **The truth comes from the engine and the lake**, never from a
   statement's text: the parser's statement type, the bound plan, the
   lake's snapshot and change feed. A rule on a statement's words is a
   defect.
2. A call is one transaction and one snapshot, in stages: analyse,
   admit, execute, derive, validate, bring up to date, commit, answer.
   Writes run one after the other on one connection; reads beside it.
3. A write carries a reason; the caller and the reason go into the
   lake's snapshot, and the lake refuses a commit without them.
4. A comment is a JSON object of stated facts: each key a declared
   property, each value in the property's shape. The ledger
   (`gloss.statement`) keeps every stated fact with who and why. A
   query reads a fact with `gloss.fact`. An agent does not replace what
   a person stated.
5. Lineage is derived from the bound plan and kept in the ledger
   (`gloss.lineage`): for each column, the columns and facts in it.
6. A view's comment says what the server keeps of its result: a table
   (`table`, with `key`, and `load` for a view over a file), a check's
   count (`check`), a measure's numbers (`measure`). The server brings
   it up to date in the call that changed something the view reads.
7. A call's answer says what it did: what the change feed holds for the
   tables it touched, the checks not green, the measures that moved.

Agents are observed, not restricted: every call is recorded, every
change is a snapshot that can be read back. Closed are only what cannot
be undone or leaves the lake: the engine's switches, the lake's
maintenance, the ledger's own rows, a kept table, a file read outside
a load, and a person's word.

One crate, one responsibility; in `crates/core` one module per stage or
thing. A file that grows with every feature is the sign to stop and
design.

## How we work

- **DuckDB first.** Before building anything, check with the DuckDB CLI
  what DuckDB and DuckLake already do on the pinned release. What they
  do is used as it is. glossdb loads nothing into the engine and adds no
  SQL dialect.
- **Versions are checked, not inherited.** The toolchain, the crates and
  DuckDB are looked up when a file that names them is written. A file
  taken from another repository is read first, for what it assumes and
  for whether it is current.
- **Walk it as the agent does.** A change to what an agent reads or is
  refused is walked on a running server over MCP before it is reported.
- **Tests assert behaviour, not wording**: rows, a snapshot's author, the
  code of a refusal. A test's name says what it protects.
- **Plain language** in everything a person or an agent reads. A report
  says for whom, what it does for them, and what does not work.
- **Small.** A change deletes what it makes unnecessary.
- **Before a commit**: `cargo fmt --check`, `cargo clippy --workspace
  --all-targets -- -D warnings`, `cargo test --workspace`. Commit
  locally after a green step. Pushing is the project lead's.

## What the lake does (measured: DuckDB 2.0.1, DuckLake 1.1)

- Comments on tables, columns and views are versioned per snapshot. A
  view read `AT (VERSION => n)` runs its definition of then, on the
  tables as of then.
- A snapshot carries author, message and what changed. With
  `require_commit_message` the lake refuses a commit without a message.
- An open transaction shows its uncommitted comments in the catalog; a
  rollback removes comment, view and rows together.
- `CREATE OR REPLACE VIEW` and `CREATE OR REPLACE TABLE` make a new
  object, and its comments are gone. The server puts them back within
  the call (`carry_over`), so a stated fact lasts until it is withdrawn.
- Every row of a table has `snapshot_id`, the snapshot that wrote it,
  without a column for it. In the transaction that writes the row it
  reads as NULL.
- `json_serialize_plan` binds a statement without running it and
  returns the plan, for every kind of statement, also on objects the
  open transaction made. It fails for a statement that scans a file,
  and says so by `error_type`.
- The change feed (`ducklake_table_changes('lake', schema, table, from,
  to)`) gives every inserted, deleted and updated row of a committed
  snapshot; it has nothing for an open transaction.
- A transaction writes one attached database; the temporary schema is
  the exception, so the fresh rows of a kept query are held there.
- A read-only transaction stops writes to lake tables, and does not
  stop `ducklake_set_option`.
- `ALTER TABLE` and row changes on the same table commit in one
  snapshot.
- `AT (VERSION => n)` takes a literal only, and `query_table` takes no
  `AT`: a macro cannot compare two snapshots of a table it is given.
  `SUMMARIZE` failed with a conversion error on a view with date
  columns.
- `json_transform_strict` checks a JSON value against a structure; every
  field of the structure is required.
- Not there: user-defined types, primary and foreign keys, `CHECK`
  constraints, roles, a statement that sets a tag other than the
  comment.

## Open

`ARCHITECTURE.md` sections 6 and 7 hold what does not work yet and what
is not tested. Beyond those:

- Sign-in. The caller's identity and kind then come from the token.
- Tests of the interfaces; telemetry.
- A page for people: questions to answer, facts to approve.
- A data contract as an export of what the lake holds.
