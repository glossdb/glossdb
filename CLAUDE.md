# glossdb: working rules

glossdb is the data backend for agents whose work has to be auditable.
It sits in front of a DuckLake. An agent writes the DuckDB SQL it
knows; glossdb makes each change carry who and why, each assumption a
stated fact a person can approve, each check run again at every write.
`README.md` says what it does; this file says how we work on it.

## What this repository holds

The product and nothing else: DuckDB and the lake behind one writer
(`crates/engine`), what a statement is and reads (`crates/plan`), the
engine being replaced (`crates/lake`), the server (`crates/server`),
the architecture the code is being rebuilt to (`ARCHITECTURE.md`), the
page it serves to agents
(`crates/server/src/reference.md`), their tests, the README, the
licence and the CI workflow.

- **No business meaning anywhere.** As soon as a name has one, the
  product has a bias. The served page uses placeholders
  (`<schema>.<table>.<column>`). Tests use names without meaning (`s`,
  `t`, `a`, `n`, `p`).
- **No evaluation here.** Cases, runners, scorers and the briefings of
  test agents live in `../glossval`.
- **No vocabulary of ours.** Three properties are declared at the
  start, `check`, `measure` and `key`, because the server reads them.
  Every other property is declared by whoever uses the lake.
- **Domain-specific instructions are a feature to design** with the
  project lead, not an example to slip in.
- **Before a file goes in**, say in one sentence what it is and why the
  product needs it.

## The design

1. A call is one transaction.
2. A write carries a reason; the caller and the reason go into the
   lake's snapshot, and the lake refuses a commit without them.
3. A comment is a JSON object of stated facts: each key a declared
   property, each value in the property's shape. It is checked before
   the commit, on the state the call leaves behind.
4. The ledger (`gloss.statement`) keeps every stated fact with who and
   why. A query reads a fact with `gloss.fact`. An agent does not
   replace what a person stated.
5. A check is a view whose comment carries `check`. It runs after each
   write; its count is stored with the snapshot.
6. Every write is measured.
   - A measurement is one number about a subject, or about one part of
     it, at a snapshot (`gloss.measurement`). The subject is named as in
     the ledger.
   - Every table and view gets `row_count`, every column `null_values`,
     `distinct_values` and, for numbers, `sum`.
   - A measure of one's own is a view whose comment carries `measure`,
     as a check is a view whose comment carries `check`. It returns
     `value`, or `part` and `value`.
   - A table or view whose comment carries `key` has its changed values
     counted per column against the snapshot before (`gloss.change`).
   - Drift is what a write moved (`gloss.drift`): a measurement that
     differs from the one before, a part that came or went, a counted
     change. Its cause is read from its snapshot: the facts stated in it
     (`gloss.statement`, by the lake's `snapshot_id`) or the rows loaded
     in it. `gloss.decision_effect` reads it by a person's decision.
   - A target is a check that reads a measure (`gloss.measured`).
   - A check says whether the data agrees with a rule its author can
     rewrite; a measure does not depend on the rules.

The server reads three properties and declares them at the start:
`check`, `measure`, `key`.

Agents are observed, not restricted: every call is recorded, every
change is a snapshot that can be read back. Closed are only what cannot
be undone or leaves the lake: the engine's switches, the ledger's own
rows, and a person's word.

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
  object, and its comments are gone. The engine puts them back within
  the call (`carry_over`), so a stated fact lasts until it is withdrawn.
- Every row of a table has `snapshot_id`, the snapshot that wrote it,
  without a column for it.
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

- Sign-in. The caller's identity and kind then come from the token.
- Roles in the lake, when DuckLake has them: today "an agent does not
  write a person's tables" is a rule on the statement's text.
- Every check runs and every table and view is measured after every
  write, whether or not the write touched it.
- Lineage: which tables and views a write can affect. It is parked
  until it is needed, for example for reporting.
- Drift names a write, not a fact: a write that states several facts
  shows their joint effect.
- A view over files outside the lake drifts without a write; it is
  measured at the next one.
- Tests of the interfaces; telemetry.
- A page for people: questions to answer, facts to approve.
- A data contract as an export of what the lake holds.
