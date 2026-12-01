# glossdb

The data backend for agents whose work has to be auditable.

An agent writes plain DuckDB SQL on a DuckLake. glossdb sits in front of
the lake and makes that work answerable:

- **Every change carries who and why.** A call that changes anything
  needs a reason. The caller and the reason are written into the lake's
  snapshot.
- **Every assumption is a stated fact.** A comment on a table, a column
  or a view is a JSON object of declared properties. A query reads a
  fact from the ledger, so an assumption is data a person can approve
  and change, not a number inside a view.
- **The lake knows what is in each column.** For every view and every
  table a statement fills, the columns and the stated facts that flow
  into each value are kept, read from the plan DuckDB binds.
- **A change says what it did to the data.** An output is a view whose
  rows the server keeps in a table and brings up to date in the call
  that changed something the view reads. The call's result lists the
  rows and values that changed, the checks that are not green and the
  measures that moved.
- **A file is loaded, not queried.** A load keeps the file's rows in a
  table; run again, it shows what the source changed, the rows it
  deleted included.
- **A check is a view** that returns the rows breaking a rule. It runs
  again when something it reads changed.
- **A past figure comes back with the facts of its time.** The lake
  keeps every version of the data, the views and the stated facts.
- **A person outranks an agent.** An agent does not replace what a
  person stated.

DuckDB and DuckLake run as they ship. glossdb loads nothing into the
engine and adds no SQL dialect.

## Status

Early. The interfaces are served without sign-in
(`GLOSSDB_INSECURE_OPEN=true`); do not expose them. The lake is a
directory on one machine.

## Run it

Requires Rust (the version in `rust-toolchain.toml`) and network access
on the first start, when DuckDB installs its `ducklake` extension.

```bash
cargo build --release
GLOSSDB_INSECURE_OPEN=true target/release/glossdb --workspace ./lake
```

The server listens on `127.0.0.1:8080`. The workspace directory holds
the lake's catalog, its files and `calls.jsonl`, the record of every
call.

## Connect an agent

Any MCP client with the streamable HTTP transport:

```bash
claude mcp add --transport http glossdb http://127.0.0.1:8080/mcp
```

The server has one tool, `sql`, and one page,
`doc://glossdb/reference.md`
([the same text](crates/server/src/reference.md)). `/<schema>/mcp` opens
every call on that schema.

The page says what holds in the lake. How to do one job in it is a
skill, served over MCP (the skills extension) and readable as a
resource at `skill://<name>/SKILL.md`:

| Skill | The job |
|---|---|
| [`explore`](skills/explore/SKILL.md) | look at sources and at what the lake holds, before building |
| [`agree`](skills/agree/SKILL.md) | a data contract with the owner of an output, before the build |
| [`build`](skills/build/SKILL.md) | an output table a person can sign and other agents answer from |
| [`reload`](skills/reload/SKILL.md) | the next delivery: what it changed, whether it can be trusted |
| [`audit`](skills/audit/SKILL.md) | how a table's values came about, from the lake alone |

`--skills <dir>` serves the skills of a folder beside these, one folder
per skill.

## As a person

Statements go to the query endpoint, a write's reason as `?reason=`:

```bash
curl -s -X POST 'http://127.0.0.1:8080/query' \
  --data-binary 'SELECT * FROM gloss.statement ORDER BY stated_at'
```

What arrives here is recorded as a person's. On either interface a
caller names itself in the header `x-glossdb-actor`; without sign-in
that name is not verified.

## What the lake answers

| Question | Read |
|---|---|
| Which facts are stated, by whom, why, since when? | `gloss.statement` |
| What changed, by whom, why? | `lake.snapshots()` |
| What is in this column: which columns, which facts? | `gloss.lineage` |
| Which checks are not green now? | `gloss.check_state` |
| What did each check say each time it ran? | `gloss.check_result` |
| Which rows and values did a write change? | `ducklake_table_changes('lake', …)` |
| Which measures did a write move? | `gloss.drift` |
| Where do the files come from, and when were they loaded? | `gloss.source`, `gloss.load` |
| What did a person's decision do to the data? | `gloss.decision_effect` |
| Which facts did that write state? | `gloss.statement`, by `snapshot_id` |
| What was this table or view at an earlier snapshot? | `SELECT * FROM <name> AT (VERSION => <snapshot>)` |
| What waits for a person? | `gloss.question` |

## Layout

- `crates/engine`: DuckDB and the lake behind one writer and a bounded
  queue, readers beside it.
- `crates/plan`: what a statement is, writes and reads, from the plan
  DuckDB binds; column lineage.
- `crates/core`: the ledger, the stages of a call, stated facts,
  lineage, kept tables, checks and measures.
- `crates/server`: the interfaces and the record of calls.
- `ARCHITECTURE.md`: why it is built this way, and what was measured.

## Develop

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Licence

Apache 2.0.
