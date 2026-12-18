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
- The steps of bringing the model up to the lake are debug events, `step`, with `ms`: the columns and stand-ins, the macros,
  the plans, the columns that are gone.

## Measured: the six-system lake (10 December 2026)

A release build on a laptop, on a lake made by this code from the recorded calls of a
test run: six sources and one contract, 187 tables, 363 views (outputs over six sources
each, with `UNION ALL BY NAME` and stars; 72 checks). Each call in a process of its own.
"Before" is the code before the server kept a model (the graph worked out per question,
a view's columns asked from the engine by every read, passes after a call).

Opening the lake fills the model: about 0.35 s on a lake of 358 views (16 December 2026), of which 130 ms are the views'
columns, asked from the engine on several connections, 45 ms the macros and 26 ms the plans of the views; on one connection 1 s. No call
pays for it. After a commit that moved a definition, the views above the change are read again: 250 to 400 ms for the whole
call where a column is added to the table most views read, against 440 to 560 ms with polyglot-sql.

| Read | Before | Now |
|---|---|---|
| `gloss.columns` of a contract (1,028 columns) | 310 ms | 4 ms |
| `gloss.downstream` of a source table (27 views) | (a join on the whole graph) | 6 ms |
| `gloss.checks` of a contract | 10 ms | 54 ms |
| `gloss.broken_views` of a contract | 36 ms | 13 ms |
| `gloss.column_lineage` of an output over six sources | 66 ms | 9 ms |
| `gloss.column_lineage` of a check of 28,000 characters | 191 ms | 9 ms |
| `gloss.column_impact` of a source table's column | 357 ms | 8 ms |

The answers are the same rows as before (lineage and impact compared by a checksum of
every row). `gloss.checks` is slower than before: it is read from the facts of its
schema now, one definition, where it had a read of its own.

`gloss.contract` (18 December 2026, another lake: one schema of 260 views and 40 checks with 1,600 facts, and a source of
one table): 77 ms for the schema, 74 ms for the source, read to the end. It does not grow with the contract: the facts of
a schema cost 18 ms whatever their number, and the contract reads them three times (itself, what nobody stated, the keys).
The three reads it replaced took 17, 34 and 36 ms, in three calls. A read sends 45,000 characters at most, about 200
terms: a larger contract is read view by view (`WHERE object_name = '<view>'`), at the cost of the whole; the error of
the call says to read less. A question asked on that schema: 23 ms, 16 ms before the call said whether its subject
names something.

A load of a `full` source, one table of 300,000 rows and six columns (the same day): 210 ms where the delivery is the
table already (194 ms when it was merged by the key), 245 ms where one row in a hundred changed, one went and one came
(239 ms). The first load: 453 ms (442 ms).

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
views about 2.7 s, once, on one connection. Accepted as rare (the lead, 10 December).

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
