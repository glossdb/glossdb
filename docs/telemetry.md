# Logs, traces, metrics: OpenTelemetry

On the design of `ARCHITECTURE.md` and `docs/errors.md`. Nothing of this is run: the spike
only prints step times. The stack is the one the earlier product ran. Crate versions checked on crates.io on 2026-12-06.

## For whom, and what it is not for

| Reader | Question | Answered by |
|---|---|---|
| Operator | is the server up, what fails, what is slow | telemetry |
| The lead, us | does the design hold in use: how long the server works after a call, what the fresh state costs | telemetry |
| Auditor, owner, agent | who changed what and why; what is red | the lake, not telemetry |

Telemetry holds no fact about the data. Who and why are the snapshot's author and
message. A span carries the snapshot id, which is the join to the lake.

## What a call emits

One span per call, with children for the parts that cost time. The names are ours; the
attributes follow OpenTelemetry's conventions where one exists (`error.type`,
`otel.status_code`).

| Span | When | Attributes |
|---|---|---|
| `call` | every call | `call_kind` (read, write), `actor`, `interface`, `statement_count`, `snapshot_id`, `code`, `error.type` (the engine's kind), `statement_number` of a failure |
| `transaction` | every call | `rows_changed` |
| `after` | a writing call that committed | `tables_built`, `row_views_written` |
| `build` | per table a load or a changed build view fills | `schema`, `table`, `rows_delivered`, `columns_added`, `error.type` |
| `state_after_call` | a writing call that touched something | `reads_run`, `checks_with_rows`, `filters_broken`, `facts_not_understood`, `views_broken` (counts) |

All of these attributes are logged. They are names of objects, counts, codes and
times: no row of data and no statement text. Two can carry something personal or a
value: `actor` is a name, and the engine's message of a failed statement can quote a
value. Both stay for now.

- A span is an error (`otel.status_code = ERROR`) only for `internal` and `deadline`.
  A `statement` error is the caller's and is not a server error.
- Logs are events inside these spans, so each carries the trace id: an engine error
  with its code and the statement's number; a load the engine stopped.
- Metrics: two, calls by `kind` and `code`, and the duration of a call. More are added
  where a bottleneck is found (an issue).
- A view read at the door is a debug event, `view read at the door`, with `ms`,
  `characters` (the length of the view's query) and `read` (whether polyglot could
  read it). No metric for it: the two above come first.

## Measured: the six-system lake (10 December 2026)

A release build on a laptop, on a lake made by this code from the recorded calls of a
test run: six sources and one contract, 187 tables, 363 views (outputs over six sources
each, with `UNION ALL BY NAME` and stars; 72 checks). Each call in a process of its own.
"Before" is the code before the server kept a model (the graph worked out per question,
a view's columns asked from the engine by every read, passes after a call).

Opening the lake fills the model: about 0.6 s here, of which 320 ms is the engine
binding all 363 views once and about 300 ms polyglot-sql reading them for their column
edges (6,960 rows). No call pays for it. After a commit that moved a definition,
the views above the change are bound and read again (about 1 ms each for either).

| Read | Before | Now |
|---|---|---|
| `gloss.columns` of a contract (1,028 columns) | 310 ms | 4 ms |
| `gloss.downstream` of a source table (27 views) | (a join on the whole graph) | 6 ms |
| `gloss.facts` of a contract (864 facts) | 337 ms | 55 ms |
| `gloss.checks` of a contract | 10 ms | 54 ms |
| `gloss.unspecified` of a contract | 332 ms | 63 ms |
| `gloss.contract` | 392 ms | 78 ms |
| `gloss.odcs` (a document of 140,000 characters) | 364 ms | 94 ms |
| `gloss.broken_views` of a contract | 36 ms | 13 ms |
| `gloss.column_lineage` of an output over six sources | 66 ms | 9 ms |
| `gloss.column_lineage` of a check of 28,000 characters | 191 ms | 9 ms |
| `gloss.column_impact` of a source table's column | 357 ms | 8 ms |

The answers are the same rows as before (lineage and impact compared by a checksum of
every row). `gloss.checks` is slower than before: it is read from the facts of its
schema now, one definition, where it had a read of its own.
The lineage reads no longer run polyglot-sql: they follow the model's column edges.

| Writing call | Before | Now |
|---|---|---|
| a row into a table of the metadata (a remark) | 528 ms | 24 ms |
| a new view over an output | 1,344 ms | 246 ms |
| a fact on a column of an output | 3,208 ms | 163 ms |
| a fact on a column of a source table | 1,318 ms | 219 ms |
| ten rows into a source table | 1,042 ms | 2,980 ms |
| a load of all six sources (143 tables) | 9.2 s | 11.9 s |
| the 19 calls that build this lake | 24.2 s | 15.9 s |

The two that got slower run more checks than before, on purpose: every check that reads
a table whose rows changed, through any views between (20 after the ten rows), where
before only the checks that name the table ran (2). One of the 20 takes 0.7 s.

On a generated lake of 10,000 views in ten layers (a spike, 10 December): filling the
edges takes 83 ms, everything above one table (2,661 views) is read in 3 ms. The engine
binds a view ten layers deep in 44 ms and the 500 views of one schema in 2 s, so the
start of the server on such a lake is of the order of a minute, and a changed column under 2,661
views about 2.7 s, once, and about as much again for polyglot-sql reading them (estimated
from 1 ms a view, not run). Accepted as rare (the lead, 10 December).

## The stack

| Crate | Version | For |
|---|---|---|
| `tracing`, `tracing-subscriber` | 0.1.44, 0.3.23 | spans and events in the code; JSON lines on stdout |
| `tracing-opentelemetry` | 0.34.0 | spans to traces; its metrics layer |
| `opentelemetry`, `opentelemetry_sdk`, `opentelemetry-otlp` | 0.33.1 | export over OTLP |
| `opentelemetry-appender-tracing` | 0.33.1 | events to logs with the trace id |

Export happens only when `OTEL_EXPORTER_OTLP_ENDPOINT` is set. Without it the server
writes JSON lines to stdout and nothing else. A client's `traceparent` is taken up, so
an agent's trace continues into the server. No file of ours is written per call.

## Where it is weak

1. Not run on this design. The old product ran the stack without metrics.
2. The cost per call is not measured.
3. `actor` on a span is a name. Where telemetry goes to an outside service, that is the
   operator's decision; the page for it has to say so.

## Decided by the lead

1. No statement text in telemetry. Keeping an agent's statements to follow how it came
   to a result is a separate design, later (an issue).
2. Metrics: only calls and their duration to start.
