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
| `transaction` | every call | `rows_changed`, `tries` (after `busy`) |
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
  with its code and the statement's number; a load the engine stopped; a retry.
- Metrics: two, calls by `kind` and `code`, and the duration of a call. More are added
  where a bottleneck is found (backlog).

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
   to a result is a separate design, later (backlog).
2. Metrics: only calls and their duration to start.
