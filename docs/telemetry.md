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
| `after` | a writing call that committed | `passes`, `tables_built`, `row_views_written` |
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

## Measured: reading views (9 December 2026)

A release build on a laptop, on a test lake of 143 tables and 358 views. polyglot-sql
from our fork (0.14.6 with our three changes).

| What | Time |
|---|---|
| The engine binds every view of the lake to give their columns (`duckdb_columns()` with no filter it can use), first time after the process starts or after a call that changed a table's or view's definition | about 330 ms, near 1 ms per view |
| The engine gives the columns of one view, or of one schema's views, named as values in the `WHERE` | 5 ms, 20 ms |
| The same again, also after calls that only changed rows | about 6 ms |
| `gloss.lineage` of an output over 8 tables, 2 views deep | 70 to 90 ms |
| `gloss.dependent` of a table's column, 26 views above the table | 270 to 300 ms |
| `gloss.hop` over all 358 views at once | about 290 ms |

Where the time goes:

- The engine binds only the views a read names, when the names stand in the `WHERE` as
  conditions of their own with values or a macro's parameters. A row comparison
  (`(schema_name, object_name) = (…)`), a join, a subquery or `json_each` beside the
  rows does not reach it, and every view is bound.
- The engine names a part of a schema by the part alone (`_checks`) and says whose it is
  in `duckdb_schemas()`. So a schema with its parts cannot be named to the engine as a
  value: `gloss.column` for one schema, and with it one schema's facts on view columns
  (`gloss.object_fact`, `gloss.fact`), bind every view. Named by object (`object_name =
  '…'`) it binds only views of that name: 10 ms.
- Not binding any view: facts on tables and views themselves, so `gloss.check_state`
  (10 ms) and `gloss.key_now` (20 ms); the columns of tables (`kind = 'table'`).
- Binding every view: `gloss.hop` (so `gloss.lineage`, `gloss.dependent`),
  `gloss.column_gone`, `gloss.not_stated`, and facts on columns read by schema or for
  the whole lake.
- `gloss.dependent` and the read over all views cost the same because two views carry
  nearly all of it: two checks of 40 and 47 parts of `UNION ALL`, 136 ms and 150 ms each
  in polyglot. Every other view on the way takes 3 to 10 ms. Views are read in parallel.
- polyglot's time grows faster than the query with the number of parts of a `UNION ALL`:

  | Parts of `UNION ALL`, two columns each | polyglot | of it outside its set-operation facts |
  |---|---|---|
  | 50 | 0.15 s | not measured |
  | 100 | 0.9 s | 0.14 s |
  | 200 | 7.3 s | 0.5 s |
  | 400 | 286 s | 2.0 s |
  | 513 and more | refused in milliseconds by polyglot's depth guard (512) | |

  Most of it is in `collect_set_operation_facts` (`query_analysis.rs`): at each level of
  the chain it works out the projections of the whole chain below again. We do not use
  that part of the answer, and polyglot has no option to leave it out. The engine's own
  parser reads the 400 parts in 5 ms.
- From 65 parts on, polyglot's lineage stops at a name inside the query
  (`MAX_LINEAGE_DEPTH`, reported as tobilg/polyglot#604). The reads say so with `basis`
  `not read`.

What this means in use: a view with a few hundred parts of `UNION ALL` makes the call
that creates it wait for seconds to minutes, inside the call's deadline, and makes each
lineage read that passes it wait as long. Nothing here is tuned.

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
4. The spike's passes are transactions of the server; whether each becomes a span or
   only a count on `after` is open. A count is the start.

## Decided by the lead

1. No statement text in telemetry. Keeping an agent's statements to follow how it came
   to a result is a separate design, later (an issue).
2. Metrics: only calls and their duration to start.
