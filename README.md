# glossdb

The data backend for agents whose work has to be auditable.

An agent writes plain DuckDB SQL on a DuckLake. glossdb sits in front of
the lake and makes that work answerable:

- **Every change carries who and why.** A writing call names its
  reason. The caller and the reason are written into the lake's
  snapshot.
- **Every assumption is a stated fact.** A comment on a table, a view
  or a column is a JSON object of properties: what it means, its unit,
  the values it may take. The lake keeps every version of it, with who
  stated it and why.
- **The model is stated too.** What one row is, whether a table is a
  fact or a dimension, which column is a measure, its unit and how it
  adds up, what an empty value means. An agent reads it before it sums
  anything.
- **What an agent works towards is a data contract**: everything that is
  stated on a source or an output, which its owner accepts.
  `gloss.contract('<schema>')` lists it term by term: what each rests on
  (a person decided it, the lake measures it, or it is assumed), what
  nobody said yet, and the questions with their answers.
- **A rule is a filter or a check.** A filter is stated on a column
  and shows, row by row, what breaks it. A check is a view that returns
  the rows breaking a rule.
- **A change says what it did.** The answer to a writing call carries
  the state, computed then, of what the call touched: what the checks
  find, the rows that break a filter, facts that are not understood,
  views the engine no longer accepts.
- **Nothing is refused but what the engine refuses, and a view whose
  lineage cannot be read.** What is wrong with the data or with a
  statement about it is shown, not blocked.
- **The state is a query.** No measurement is stored beside the data. A
  table, an output or a check is read now or as of an earlier snapshot.
- **What only a person knows is a question.** An agent writes it into
  the lake and names the term it is about; the person answers in a card,
  and the answer decides that term.

DuckDB and DuckLake run as they ship. glossdb loads nothing of its own
into the engine and adds no SQL dialect.

## Status

Early. The interfaces are served without sign-in
(`GLOSSDB_INSECURE_OPEN=true`); do not expose them. `ARCHITECTURE.md`
says what is open.

## Run it

Requires Rust (the version in `rust-toolchain.toml`) and network access
on the first start, when DuckDB installs its `ducklake` extension.

```bash
cargo build --release
GLOSSDB_INSECURE_OPEN=true target/release/glossdb --workspace ./lake
```

The server listens on `127.0.0.1:8080`. The workspace directory holds
the lake's catalog and its files.

### As a container

The image (`Dockerfile`) runs one file of DuckDB statements at its start, `/etc/glossdb/init.sql`
([`init.sql`](init.sql)): the extensions it loads, its secrets, the lake attached
`AS lake`, and what a call may reach. Each `${NAME}` in the file is a variable of the environment;
the server puts the value there as a SQL string, and stops where one is not set. So the file
holds no secret, and it does not matter which platform sets the variables.

```bash
docker build -t glossdb .
docker run --env-file deployment.env -p 8080:8080 glossdb
```

The file of the image is for a catalog in PostgreSQL and files in a store that speaks S3: Cloudflare R2,
Amazon S3, Google Cloud Storage with its HMAC keys, SeaweedFS. The database and the bucket exist. It needs:

| Variable | Value |
|---|---|
| `POSTGRES_HOST`, `POSTGRES_DATABASE`, `POSTGRES_USER`, `POSTGRES_PASSWORD` | the catalog |
| `S3_ENDPOINT` | the store's address: `<account>.r2.cloudflarestorage.com`, `s3.<region>.amazonaws.com`, `storage.googleapis.com`; with `http://` before it for a store without HTTPS |
| `S3_REGION` | the bucket's region; `auto` for R2 |
| `S3_BUCKET`, `S3_KEY_ID`, `S3_SECRET` | the bucket and its key |

The server itself needs `GLOSSDB_INSECURE_OPEN=true` and, in `GLOSSDB_ALLOWED_HOSTS`, the host names agents
call it by.

Where a deployment needs something else, such as Azure's store, give it a file of its own: mounted over this
one, or copied over it in an image built on this one. An extension that is not in the image is added when it
is built, `--build-arg EXTENSIONS="ducklake postgres httpfs spatial"`, and loaded in the file.

The log is JSON lines on standard output: one line per call, without
statement text and without data.

## Connect an agent

Any MCP client with the streamable HTTP transport:

```bash
claude mcp add --transport http glossdb http://127.0.0.1:8080/mcp
```

The server has two tools. `sql` runs DuckDB SQL: without a `reason` in a
read-only transaction, with a `reason` as a change that is recorded with the
caller's name. `ask` shows the open questions of a schema to its owner.

The server's instructions describe the lake: its objects, what a source and an
output contract contain, and what is expected when a schema is created and when
a later delivery is loaded. The task itself comes from the user. The SQL for
each object and the format of each result are on one page, the resource
[`doc://glossdb/reference.md`](crates/server/src/reference.md). The table
`gloss.reads` lists the lake's views and macros.

The server brings one skill, [`review`](skills/review/SKILL.md), served over MCP
(the skills extension). The user starts it, in Claude Code with
`/glossdb:review <schema>`. The reviewing agent compares the data contract with
the data and records each finding as a data quality check or a question to the
owner. A review in a new session is independent of the session that built the
schema.

`--skills <dir>` serves the skills of a folder beside it, one folder
per skill. `kits/` holds skills for a line of business: `finance`,
`supply-chain` and `marketing`. Each says what the tables usually are, what
always holds, which words mean two things and how the figures add up, and can
be held against a contract that exists. Serve them with `--skills kits`.

## As a person

Statements go to `/sql`. Add the reason as `?reason=` to change the lake:

```bash
curl -s -X POST 'http://127.0.0.1:8080/sql' --data-binary "FROM gloss.contract('<schema>')"
```

What arrives here is recorded as a person's. On either interface a
caller names itself in the header `x-glossdb-actor`; without sign-in
that name is not verified. `/<schema>/ask` is the card with the open
questions of a source or output, as a page.

## What the lake answers

| Question | Read |
|---|---|
| What is stated on a source or output, by whom, why, what does each term rest on, what did nobody state yet, and has its owner accepted it? | `gloss.contract('<schema>')` |
| What changed, by whom, why, when? | `lake.snapshots()` |
| What does each check find now, and which dimension of quality does it measure? | `gloss.checks('<schema>')` gives its query |
| Which rows break a stated filter? | `<schema>._rows.<table>` |
| What does a view depend on, and what depends on a table, through every view, macro and filled table between? | `gloss.upstream('<schema>', '<view>')`, `gloss.downstream('<schema>', '<table>')` |
| Is a view built on a column that is gone? | `gloss.broken_views('<schema>')` |
| What was a person asked, what did they answer, and what still waits? | `gloss.questions('<schema>')` |
| What was this table, output or check at an earlier snapshot? | `FROM <name> AT (VERSION => <snapshot>)` |

## Layout

- `crates/engine`: DuckDB and the lake: a connection per call, one error
  with five codes.
- `crates/core`: a call, writing or reading; the server's work after a
  writing call; the answer. Its SQL is in `crates/core/sql`.
- `crates/server`: MCP, HTTP, the cards, the instructions served to agents.
- `skills/`: the skill served to agents. `kits/`: skills for a line
  of business, served with `--skills kits`.
- `ARCHITECTURE.md`: the design and what was measured. `docs/`: what a
  caller receives; logs and traces.

## Develop

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Licence

Apache 2.0.
