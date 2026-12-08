# glossdb: working rules

glossdb is the data backend for agents whose work has to be auditable.
It sits in front of a DuckLake. An agent writes the DuckDB SQL it
knows; glossdb makes each change carry who and why, each assumption a
stated fact, and says after each change what it did to the data.
`README.md` says what it does, `ARCHITECTURE.md` how it is built and
what was measured; this file says how we work on it.

## Where things are

| Place | Holds |
|---|---|
| `ARCHITECTURE.md` | the design, agreed with the project lead |
| `docs/errors.md` | what a caller receives: codes, answers, the served context |
| `docs/telemetry.md` | logs, traces, metrics |
| `.claude/plans/plan.md` | the order of work; the step in hand |
| `.claude/plans/backlog.md` | known gaps and ideas for later; nothing in it gets a first step now |
| `.claude/plans/guardrails.md` | how we keep the product small (draft) |
| `crates/engine` | DuckDB and the lake: the session, typed reads, the error with its five codes |
| `crates/core` | a call, writing or reading; the server's work after a writing call; the answer |
| `crates/core/sql` | every statement of ours, in `.sql` files: our tables, the views and macros, one file per step |
| `crates/core/tests` | the walk: one test per scenario of the design |
| `crates/server` | the interfaces: MCP with the skills, HTTP, the cards, the page served to agents (`src/reference.md`) |
| `skills/` | the product skills served to agents |
| `kits/` | skills for a line of business (finance, supply chain, marketing), served only where a server is started with `--skills kits` |
| `target/spike`, `target/design` | spikes and drafts; free, not committed |

A file that fits nowhere here is a question to the project lead, with
one sentence on what it is and why the product needs it.

## Who decides what

- **The project lead**: the architecture, the dependencies and the ecosystem, any new
  structure in the core, how the server works.
- **Claude**: the data engineering the product carries: the skills, the served page
  and the property list (the metadata). They are written from the practice of the
  trade, concretely, with statements that run, and are built, tested and committed
  without asking. What goes to the lead is a result, or a question about the
  architecture.
- When runs keep showing the same thing, find the cause across the runs before the
  next run and before reporting.

## What this repository holds

The product and nothing else.

- **No business meaning in the core.** The served page and the core skills use
  placeholders (`<schema>.<table>.<column>`). Tests use names without meaning.
  What a line of business knows is a kit under `kits/`: text and statements on the
  core's vocabulary, no code.
- **No evaluation here.** Cases, runners, scorers and the briefings of
  test agents live in `../glossval`.
- **A kit is for a business of small to medium size** whose data team is the CFO and
  their controllers. It names what the tables usually are, what always holds, the
  words that mean two things and how the figures add up, and it can be held against
  a contract that exists. It decides nothing for the owner.

## The design, in short

`ARCHITECTURE.md` holds it. Five rules follow from it and are checked
before a commit:

1. We refuse nothing. Only the engine's own error stops a call. What is
   wrong shows red.
2. No measurement is stored. The state of a table, a view or a check is
   computed when it is read, now or `AT (VERSION => n)`. Stored is only
   what the lake does not show by itself: the outcome of a load.
3. What DuckLake knows is read from DuckLake: comments, views, columns,
   who, why and when.
4. Stock DuckDB and DuckLake. No extension of ours, no SQL dialect.
5. A claim about the engine is run on the pinned engine before it is
   written down.

One user, one process. Nothing is built for calls at the same moment
or for several processes: no queue, no lock, no retry of ours. The
engine keeps connections apart and its error is the answer.

SQL lives in `.sql` files; a step is one set-based statement; what
steps share is in temporary tables under the prefix `_gloss_`.

## How we work

- **Nothing an agent or a person can use is deleted without an inventory.** Before a
  simplification removes a read, a check or a function, list what each gave and put the
  list to the project lead. Simpler means less code for the same use, not fewer uses.
  The industry's standard tests stay: unique, not null, accepted values, relationships.

- **From the plan.** Product code is written for the step in hand in
  `.claude/plans/plan.md`. A step's first commit deletes the tests of
  what changes; it ends with the feature working as an agent or a
  person uses it.
- **Stuck means stop and ask.** No mechanism is added to get past a
  finding. Say what was found and what was tried.
- **Later goes to the backlog.** A gap or an idea the step does not
  need is written to `.claude/plans/backlog.md`, not built.
- **Rather an error than a more complicated core.** Where a case is not
  designed, the engine's error or a red result stands.
- **A spike before a structure.** A new structure is tried under
  `target/spike` first, and its report says where it does not hold.
- **Versions are checked, not inherited.**
- **Walk it as the agent does** before reporting a change to what an
  agent reads.
- **Tests assert behaviour, not wording**: rows, values, a snapshot's
  author, a code. A test's name says what it protects.
- **Logs as we go.** Each step logs the call, its code and the server's
  work after it (`tracing`).
- **Plain language** in everything a person or an agent reads. A report
  says for whom, what it does for them, and what does not work.
- **Before a commit**: `cargo fmt --check`, `cargo clippy --workspace
  --all-targets -- -D warnings`, `cargo test --workspace`. Commit
  locally after a green step. Pushing is the project lead's.

## What the lake does (measured: DuckDB 2.0.1, DuckLake 1.1)

- Comments on tables, on views and on the columns of both are versioned
  per snapshot. A view read `AT (VERSION => n)` runs its definition of
  then, on the tables as of then. An alias comes before `AT`.
- A snapshot carries author, message and what changed.
- `CREATE OR REPLACE` makes a new object without its comments. Our
  facts are read by name, so a replaced view keeps them.
- Every row of a table has `snapshot_id`, without a column for it.
- A read-only transaction stops writes to lake tables; a temporary
  table works in it. It does not stop `ducklake_set_option`.
- `ALTER TABLE` and row changes on the same table commit in one
  snapshot.
- `MERGE` does not refuse a key repeated in a delivery (removed in
  2.0.1 on purpose, a fix is planned for 2.1); we raise the error.
- Rewriting a view with the same text creates no snapshot. DuckLake
  stores a view's text normalised.
- `CREATE TRIGGER` is refused on DuckLake tables; there are no
  materialized views; the SQL/PGQ community extension does not parse
  on this release.
- `AT (VERSION => n)` takes a literal only, and `query_table` takes no
  `AT`. `SUMMARIZE` failed with a conversion error on a view with date
  columns.
- Several connections of one process write at once. DuckLake runs a
  commit again by itself (`ducklake_max_retry_count` 10). Two changes
  of one row, or a comment beside an insert into the same table, end
  one of them with a transaction error at commit. Two inserts into one
  table never conflict.
- The engine uses one kind of error, `DatabaseTransaction`, for a
  conflict at commit, "no transaction is active" and a write in a
  read-only transaction. A `BEGIN` inside an open transaction loses
  what the transaction held.
- A lambda takes no subquery. `lambda v: ...` is the form; the arrow
  is deprecated.
- Not there: user-defined types, primary and foreign keys, `CHECK`
  constraints, roles.
