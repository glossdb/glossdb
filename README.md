# glossdb

A data backend for AI agents whose work must be auditable.

glossdb is an MCP server on top of a DuckLake. Agents send plain DuckDB SQL and build data contracts. Data
intelligence builds the contracts. Business intelligence uses them for reports, dashboards and answers to
business questions. glossdb is the first of these two layers.

## Data contracts

A data contract is a schema that exposes data for others to build on, with its metadata, rules, data quality
checks and questions. A `source` is a schema of tables loaded from files: its contract exposes the data as
delivered. An `output` is a schema of views on sources: its contract exposes the cleaned or aggregated data
that a consumer requested. The `owner` of a schema is the person who decides about it.

`gloss.contract('<schema>')` returns the contract, one row per table, view and described column. Each term has a basis:
decided by a person, measured by a rule or a check, or assumed by an agent. The contract also lists the terms
that are not stated yet, the latest result of each load and each check, and whether the owner accepted it.

- **Metadata** is the JSON comment of a table, view or column: its description, unit and allowed values, and
  the data model (the grain of a table, its role as fact or dimension, the measures and their additivity, the
  meaning of an empty value). An agent reads it before it aggregates. The lake keeps every version with its
  author and reason.
- **Rules** are metadata properties such as `key`, `required` and `minimum`. A row view shows the rules each
  row violates.
- **A data quality check** (`check`) is a view that returns the rows violating a rule.
- **A `question`** asks the owner what only a person knows about a term. The owner answers in a card, and the
  answer (a `decision`) decides that term.

## How the server works

- **Audit trail.** A write states a reason, stored with the caller's name on the DuckLake snapshot.
- **The result of a write** reports the current state of the objects it affected: the rows each check
  returns, the rows that violate a rule, metadata the server cannot interpret, and views DuckDB can no longer
  bind.
- **Wrong data or metadata is reported, not rejected.** A call fails only on a DuckDB error, on a view or
  macro that does not schema-qualify the lake objects it reads, on a macro with the name of a DuckDB function,
  or on a result that is too large.
- **No measurement is stored.** State is computed at query time, for the current snapshot or an earlier one.
  The only stored result is the outcome of a load, which includes the result of each check that reads a file.
- **Stock DuckDB and DuckLake**: no loadable extension of our own and no SQL dialect.

## Status

Pre-alpha. The server has no sign-in and starts only with `GLOSSDB_INSECURE_OPEN=true`: do not expose it.
`ARCHITECTURE.md` lists the open points.

## Run it

Requires Rust (the version in `rust-toolchain.toml`) and network access on the first start, when DuckDB
installs its `ducklake` extension.

```bash
cargo build --release
GLOSSDB_INSECURE_OPEN=true target/release/glossdb --workspace ./lake
```

The server listens on `127.0.0.1:8080`. The workspace directory contains the lake's catalog and data files.

### As a container

At start, the image (`Dockerfile`) runs the DuckDB statements in `/etc/glossdb/init.sql`
([`init.sql`](init.sql)). They load the extensions, create the secrets, attach the lake `AS lake` and restrict
what a call can access. The server replaces each `${NAME}` with the value of that environment variable, as a
SQL string, and does not start if one is not set. The file therefore contains no secret and works on any
platform.

```bash
docker build -t glossdb .
docker run --env-file deployment.env -p 8080:8080 glossdb
```

The image's `init.sql` is for a catalog in PostgreSQL and data files in S3-compatible storage: Cloudflare R2,
Amazon S3, Google Cloud Storage with its HMAC keys, SeaweedFS. The database and the bucket must exist. It needs:

| Variable | Value |
|---|---|
| `POSTGRES_HOST`, `POSTGRES_DATABASE`, `POSTGRES_USER`, `POSTGRES_PASSWORD` | the catalog |
| `S3_ENDPOINT` | the storage endpoint: `<account>.r2.cloudflarestorage.com`, `s3.<region>.amazonaws.com`, `storage.googleapis.com`; prefixed with `http://` for storage without HTTPS |
| `S3_REGION` | the bucket's region; `auto` for R2 |
| `S3_BUCKET`, `S3_KEY_ID`, `S3_SECRET` | the bucket and its access key |

The server itself needs `GLOSSDB_INSECURE_OPEN=true` and, in `GLOSSDB_ALLOWED_HOSTS`, the host names agents
call it by.

A deployment that needs something else, such as Azure storage, provides its own file: mounted over this one,
or copied over it in an image based on this one. An extension that is not in the image is added at build time
(`--build-arg EXTENSIONS="ducklake postgres httpfs spatial"`) and loaded in the file.

The log is JSON lines on standard output: one line per call, without statement text and without data.

## Connect an agent

Any MCP client with the streamable HTTP transport:

```bash
claude mcp add --transport http glossdb http://127.0.0.1:8080/mcp
```

The server has two tools. `sql` runs DuckDB SQL: without a `reason` in a read-only transaction, with a `reason`
as a change that is recorded with the caller's name. `ask` shows the open questions of a schema to its owner in
a card.

The server's instructions describe the lake: its objects, the content of a source and an output contract, and
what is expected when a schema is created and when a later delivery is loaded. The user gives the task. The
resource [`doc://glossdb/reference.md`](crates/server/src/reference.md) has the SQL for each object and the
format of each result. The table `gloss.reads` lists the lake's views and macros.

The server serves three skills over MCP (the skills extension), and its instructions name them. The user starts a
skill by asking for the task it covers or by naming its address, for example `skill://build/SKILL.md`.

- [`build`](skills/build/SKILL.md): build a source or an output. The skill asks the agent to have its work reviewed
  by a second agent before the owner sees an output, and to end with a report.
- [`delivery`](skills/delivery/SKILL.md): load a later delivery of a source. The skill asks the agent to find out
  whether the source and each output that reads it can still be relied on, to have the delivery reviewed by a
  second agent, and to report for each output.
- [`review`](skills/review/SKILL.md): the reviewer agent compares the data contract with the data and records each
  finding as a data quality check or a question to the owner. A review in a new session is independent of the
  session that built the schema.

`--skills <dir>` also serves the skills in a directory, one subdirectory per skill. `kits/` contains skills
for a line of business: `finance`, `supply-chain` and `marketing`. Each kit describes the typical tables, the
rules that always hold, the ambiguous terms and the additivity of the figures. An existing contract can be
compared with it.

## Over HTTP

`POST` statements to `/sql`. To change the lake, add the reason as `?reason=`:

```bash
curl -s -X POST 'http://127.0.0.1:8080/sql' --data-binary "FROM gloss.contract('<schema>')"
```

A change sent to `/sql` is recorded as made by a person. On both interfaces the caller sends its name in the
header `x-glossdb-actor`; without sign-in that name is not verified. `/<schema>/ask` is the card with the open
questions of a source or output, as a web page.

## Queries on the lake

| Question | Query |
|---|---|
| What does a data contract state, and which of its checks fail? | `gloss.contract('<schema>')` |
| What changed, who changed it, why and when? | `lake.snapshots()` |
| How many rows does each check return, and which data quality dimension does it measure? | `gloss.checks('<schema>')`; the query in `sql` counts the rows now |
| Which rows violate a rule? | `<schema>._rows.<table>` |
| What does a view depend on, and what depends on a table, through every view, macro and loaded table between? | `gloss.upstream('<schema>', '<view>')`, `gloss.downstream('<schema>', '<table>')` |
| Which views reference a column that no longer exists? | `gloss.broken_views('<schema>')` |
| Which questions were asked, what did the owner answer, and which are open? | `gloss.questions('<schema>')` |
| What was a table, an output or a check at an earlier snapshot? | `FROM <name> AT (VERSION => <snapshot>)` |

## Layout

- `crates/engine`: DuckDB and the lake: one connection per call, one error type with five codes.
- `crates/core`: a call, read or write; the work the server does after a write; the result. Its SQL is in
  `crates/core/sql`.
- `crates/server`: MCP, HTTP, the cards, the instructions served to agents.
- `skills/`: the skills served to agents. `kits/`: skills for a line of business, served with `--skills kits`.
- `ARCHITECTURE.md`: the design and the measurements. `docs/`: what a caller receives; logs and traces.

## Develop

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Licence

Apache 2.0.
