# glossdb: working rules

glossdb is the data backend for agents whose work has to be auditable:
an MCP server in front of a DuckLake. An agent writes the DuckDB SQL it
knows, to load data and to build data contracts on it; glossdb makes
each change carry who and why, each assumption a stated fact, and says
after each change what it did to the data. `README.md` says what it
does, `ARCHITECTURE.md` how it is built and what was measured; this
file says how we work on it.

## What we are after

A small core on a good architecture: the engine and the lake do most of
the work. A change is judged by the use it serves, what it deletes and
what it costs, measured. Simpler means less code for the same uses,
never fewer uses.

## Who decides what

- **The project lead**: the architecture (what is stored, what the server does when,
  the interfaces), the dependencies and the ecosystem. Pushing and deploys.
- **Claude**: the implementation inside the architecture: the SQL, the Rust, how the
  server's work is cut into steps, what it costs. And the data engineering the product
  carries: the skills, the instructions and the vocabulary (`gloss.vocabulary`), written
  from the practice of the trade, concretely, with statements that run. Both are
  decided, built, measured, tested and committed locally without asking.
- The lead is involved at two points: a design note that changes the architecture,
  before code; and the review of a finished step. Between them, no check-ins. An open
  question about the architecture waits for the lead; it is not settled by building
  one option.

## A step

Product code is written for the step in hand in `.claude/plans/plan.md`,
on a branch of its own (`step/<n>-<name>`, from `main`). A small fix
takes each part in a line or two; a new structure takes all of it.

**1. Analyse, and write the design note** (in the plan, under the step, before code):

- *The use.* Who asks what, and every place the result is read. Place a risk in the
  layout (a source or a contract, its owner, their agent) and say who would cause it
  and how often; a case nobody there produces is not designed for.
- *What is there.* The read or structure that already answers part of it; what this
  step replaces and deletes. One definition per question.
- *Who has solved it.* The engine and the lake first (a function, a catalog table,
  DuckLake's own record), then a library we have (polyglot-sql for reading SQL), then a
  standard of the trade (ODCS, the four standard tests, dimensional modelling). Run it
  on the pinned engine. We do not write what one of these gives; a new dependency is
  proposed to the lead with what was run.
- *Two ways, at least.* For each: what is stored, the steps, the cost at size, what it
  cannot do. Then the choice and why. A new structure is tried under `target/spike`,
  to compare the ways and to measure, and its report says where it does not hold.
- *The cut.* Which statement reads what. Filters first: a read starts from the schema
  named or from what the call touched, never from everything.
- *How it will be shown to work*: as an agent or a person uses it, and on which data.

A note that changes the architecture goes to the lead before code. Any other is built.

**2. Delete first.** The step's first commit removes the tests of what changes, and
the code the step replaces. Red is allowed. A test is not the specification, and one
that fails after a wanted change is rewritten or deleted without asking. Nothing is
built to keep an existing test or an existing read alive.

**3. Build** the feature as it is used. A step that only adds, for a use that was
there before, is a sign the design is missing: stop and find it. A finding on the way
is answered by the design that makes it impossible, not by a mechanism of its own; a
gap the step does not need goes to an issue with what was measured.

**4. Show it.** Few tests, written last, from the behaviour: rows, values, a
snapshot's author, a code; never wording. Walk it on a running server as the agent
does. A commit that touches SQL is timed first: every read it changes and a writing
call, each in a fresh process, on a lake of a few hundred views built by today's code;
the figures go into the commit.

**5. Hand it over for review.** `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace`, the second reader
(`.claude/skills/second-reader`), local commits whose messages each say one behaviour.
Then the brief, short: the use (for whom, what they can do now); the design in ten
lines, with the other way that was weighed and where it departs from `ARCHITECTURE.md`
(nowhere without the lead's word); what was removed; lines added and deleted and what
stands in Rust, SQL and tests; the measured cost before and after; what was walked and
on which data; what does not work; and the two or three decisions in the diff most
worth the reviewer's doubt.

The lead reviews the branch (`git diff main...step/<n>-<name>`). A review finding is
treated as any other: the cause, not the line.

## What this repository holds

The product and nothing else.

- **No business meaning in the core.** The instructions and the core skills use
  placeholders (`<schema>.<table>.<column>`). Tests use names without meaning.
  What a line of business knows is a kit under `kits/`: text and statements on the
  core's vocabulary, no code.
- **No evaluation here.** Cases, runners, scorers and the briefings of
  test agents live in `../glossval`.
- **A kit is for a business of small to medium size** whose data team is the CFO and
  their controllers. It names what the tables usually are, what always holds, the
  words that mean two things and how the figures add up, and it can be held against
  a contract that exists. It decides nothing for the owner.
- **Nothing an agent or a person can use is deleted without an inventory.** Before a
  read, a check or a function goes, list what each gave and put the list to the lead.
  The industry's standard tests stay: unique, not null, accepted values, relationships.

| Place | Holds |
|---|---|
| `ARCHITECTURE.md` | the design, agreed with the project lead |
| `docs/errors.md` | what a caller receives: codes, answers, the served context |
| `docs/telemetry.md` | logs, traces, metrics; what reading views costs |
| `.claude/plans/plan.md` | the order of work; the step in hand with its design note (local, not published) |
| the issues on GitHub, milestone `v0.4.0` | known gaps and ideas for later; none gets a first step before it is picked |
| `crates/engine` | DuckDB and the lake: the session, typed reads, our functions' registration, the error with its five codes |
| `crates/core` | a call, writing or reading; a statement read at the door; the server's work after a writing call; the answer |
| `crates/core/sql` | every statement of ours, in `.sql` files: the vocabulary, the metadata's tables per schema, the views and macros, one file per step |
| `crates/core/tests` | the walk: one test per scenario of the design |
| `crates/server` | the interfaces: MCP with the skills, HTTP, the cards, the instructions every client loads (`src/instructions.md`), the resource agents look things up in (`src/reference.md`) |
| `skills/` | the product skills served to agents, one per job |
| `kits/` | skills for a line of business, served only where a server is started with `--skills kits` |
| `target/spike`, `target/design` | spikes and drafts; free, not committed |

A file that fits nowhere here is a question to the project lead, with
one sentence on what it is and why the product needs it.

## The design, in short

`ARCHITECTURE.md` holds it. Five rules follow from it and are checked
before a commit:

1. We refuse nothing that is wrong with the data or with what was stated:
   it shows red. Only the engine's own error stops a call, and one
   acceptance rule: a `CREATE` statement the server cannot read, or a view whose
   lineage it cannot read, does not enter.
2. No measurement is stored. The state of a table, a view or a check is
   computed when it is read, now or `AT (VERSION => n)`. Stored is only
   what the lake does not show by itself: the outcome of a load.
3. What DuckLake knows is read from DuckLake: comments, views, columns,
   who, why and when.
4. Stock DuckDB and DuckLake. No loadable extension of ours, no SQL dialect.
   What SQL cannot do by itself is a function compiled into the server.
5. A claim about the engine is run on the pinned engine before it is
   written down.

What a statement is, reads and writes is taken from the engine, the lake's record or
polyglot-sql, never from rules on its text.

One user, one process. Nothing is built for calls at the same moment
or for several processes: no queue, no lock, no retry of ours. The
engine keeps connections apart and its error is the answer. Access
control (grants, authentication, who is allowed to do what) comes later,
as a design of its own; no partial step and no caution of that kind now.
The actor model is there: the roles. How they work in the product,
who acts for whom and what a person's word counts for, is work to do
like any other.

Where a case is not designed, the engine's error or a red result stands:
rather an error than a more complicated core.

**SQL is divided.** SQL lives in `.sql` files. A question takes as many
statements as it needs, each simple and set-based: an intermediate
result in a temporary table under the prefix `_gloss_`, or handed from
one statement to the next by Rust (names known only from data become
values of a generated second statement). What is lake-wide, like the
graph, is worked out once per call and shared.

## What agents are taught, and how it is confirmed

The skills, the server's instructions and the vocabulary are the product as much as the code.

- An agent brings the trade. A skill does not teach it: it names each part of the
  practice of data engineering by the name agents already know and says where it goes
  here: the statement, what the lake answers, the next move. A line stays if it names
  a place, a statement or an answer of ours. Nothing in them comes from a test case or a fault planted in one: a miss
  in a run shows a general frame that is missing, and that frame is what gets written.
- A function ships only with a measured case for it; otherwise a skill teaches it.
- `../glossval` is ours to use and extend (runners for this product:
  `tools/*.py`, one per kind of case). **Rotate the data**: a change to what agents read is
  confirmed on at least two corpora of unrelated lines of business that were not
  looked at while it was written, and not the pair of the round before; the plan
  records which. A generated case whose faults we chose never confirms alone.
- When runs keep showing the same thing, find the cause across the runs before the
  next run and before reporting. A finding is shown on a running server, against what
  the product already says about that state, before a fix is built.

## In everything

- **Plain language** in what a person or an agent reads. A report says for whom, what
  it does for them, and what does not work; it names the mechanism as it is.
- **Logs as we go** (`tracing`): the call, its code and the server's work after it.
- **Versions are checked, not inherited.**
- **Commit locally** after a green step. Pushing is the project lead's.

## What the engine and the lake do (measured: DuckDB 2.0.1, DuckLake 1.1)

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
- Rewriting a view with the same text creates no snapshot. DuckDB
  prints a view's text anew from what it parsed (every join and
  condition in brackets, a list of values as a subquery named
  `valueslist`); DuckLake stores that text as it is. DuckLake records
  a table's columns but not a view's.
- `duckdb_columns()` and `information_schema.columns` bind only the
  views a condition of its own names by a value or a macro parameter; a
  row comparison, a join, a subquery or `json_each` beside the rows
  makes the engine bind every view (about 1 ms each).
- The engine's catalogs name a part of a schema by the part alone
  (`_checks`); whose it is stands in `duckdb_schemas()` (`parent_schema`).
- A function registered through one connection is there for every
  connection of the instance.
- `CREATE TRIGGER` is refused on DuckLake tables; there are no
  materialized views; the SQL/PGQ community extension does not parse
  on this release.
- `AT (VERSION => n)` takes a literal only, and `query_table` takes no
  `AT`. `SUMMARIZE` failed with a conversion error on a view with date
  columns.
- Two inserts into one table never conflict; two changes of one row
  do, at commit. The engine's kind `DatabaseTransaction` is that
  conflict, and also "no transaction is active".
- A lambda takes no subquery. `lambda v: ...` is the form; the arrow
  is deprecated.
- Not there: user-defined types, primary and foreign keys, `CHECK`
  constraints, roles.
