# Logs, traces and metrics: OpenTelemetry

This page follows the design in `ARCHITECTURE.md` and `docs/errors.md`. None of it has been run: the spike only
prints the duration of each step. The stack is the one that the earlier product ran. The crate versions were
checked on crates.io on 2026-12-06.

## Readers, and what telemetry is not for

| Reader | Question | Answered by |
|---|---|---|
| Operator | Is the server running? What fails? What is slow? | telemetry |
| The lead and the developers | Does the design work in use: how long does the server work after a call, and what does computing the current state cost? | telemetry |
| Auditor, owner, agent | Who changed what, and why? Which rules and checks fail? | the lake, not telemetry |

Telemetry contains no information about the data. The author and the reason of a change are the author and the
commit message of its snapshot. A span carries the snapshot id, which links the span to the lake.

## What a call emits

A call emits one span, with child spans for the parts that take time. The span names are specific to glossdb. The
attributes follow the OpenTelemetry semantic conventions where a convention exists (`error.type`,
`otel.status_code`).

| Span | When | Attributes |
|---|---|---|
| `call` | every call | `call_kind` (read, write), `actor`, `interface`, `statement_count`, `snapshot_id`, `code`, `error.type` (DuckDB's error kind), `statement_number` of the failed statement |
| `transaction` | every call | `rows_changed` |
| `after` | a writing call that committed | `tables_built`, `row_views_written` |
| `build` | each table that a load or a changed build view loads | `schema`, `table`, `rows_delivered`, `columns_added`, `error.type` |
| `state_after_call` | a writing call that changed an object | `reads_run`, `checks_with_rows`, `rules_violated`, `metadata_invalid`, `views_broken` (counts) |

All these attributes are logged. They are object names, counts, codes and durations. They contain no data rows and
no statement text. Two attributes can contain personal data or a data value: `actor` is a name, and DuckDB's error
message for a failed statement can quote a value. Both are kept for now.

- A span has the status error (`otel.status_code = ERROR`) only for the codes `internal` and `deadline`. A
  `statement` error is an error of the caller, not of the server.
- Logs are events inside these spans, so each log record carries the trace id. The events are: a DuckDB error with
  its code and the statement number; a load that failed.
- There are two metrics: the number of calls by `kind` and `code`, and the duration of a call. More metrics are
  added when a bottleneck is found (tracked as an issue).
- The steps that update the server's model after a definition in the lake changed are debug events named `step`,
  with `ms`: the columns and the placeholder table of each table and view, the macros, the query plans, the
  dropped columns. A read that encounters a model version mismatch records `busy` before running the next statement.

## Measured: the six-system lake (10 December 2026)

Measured with a release build on a laptop. The lake was built by this code from the recorded calls of a test run:
six sources and one output schema, 187 tables and 363 views (output views that each read six sources, with
`UNION ALL BY NAME` and `*`; 72 checks). Each call ran in a separate process. "Before" is the code before the
server kept a model: it computed the dependency graph for each query, every read requested the columns of a view
from DuckDB, and the server made several passes after a call.

Opening the lake builds the model. On a lake of 358 views this takes about 0.35 s (16 December 2026): 130 ms for
the columns of the views, requested from DuckDB on several connections, 45 ms for the macros and 26 ms for the
query plans of the views. On one connection it takes 1 s. No call bears this cost. After a commit that changes a
definition, the server reads the views that depend on the changed object again. A call that adds a column to the
table that most views read takes 250 to 400 ms in total, compared with 440 to 560 ms with polyglot-sql.

| Read | Before | Now |
|---|---|---|
| `gloss.columns` of an output (1,028 columns) | 310 ms | 4 ms |
| `gloss.downstream` of a source table (27 views) | (a join on the whole graph) | 6 ms |
| `gloss.checks` of an output | 10 ms | 54 ms |
| `gloss.broken_views` of an output | 36 ms | 13 ms |
| `gloss.column_lineage` of an output view that reads six sources | 66 ms | 9 ms |
| `gloss.column_lineage` of a check of 28,000 characters | 191 ms | 9 ms |
| `gloss.column_impact` of a column of a source table | 357 ms | 8 ms |

The results contain the same rows as before (lineage and impact were compared by a checksum over all rows).
`gloss.checks` is slower than before: it now reads the metadata of its schema through the one shared definition,
where it had a separate query before.

`gloss.contract` (18 December 2026, on another lake: one schema with 260 views, 40 checks and 1,600 metadata
entries, and a source with one table): 77 ms for the schema and 74 ms for the source, with all rows read. The
duration does not grow with the size of the contract: reading the metadata of a schema takes 18 ms regardless of
the number of entries, and the contract reads it three times (for the contract itself, for the terms that are not
stated yet, and for the keys). The three queries that it replaced took 17, 34 and 36 ms, in three calls. A reading
call returns at most 45,000 characters. A larger contract is read one view at a time
(`WHERE object_name = '<view>'`), and each such read costs as much as reading the whole contract. The error message
of the call says to reduce the result.

`gloss.contract` with one row per table, view and column, and the result of the latest run of each check kept in
memory (21 December 2026).
Size of a whole contract in characters, on a lake that agents built (four of nine schemas; before with one row per
term, own rows):

| Schema | Rows | Terms | Before | After |
|---|---|---|---|---|
| a source, 3 tables, 6 checks | 26 | 80 | 33,920 | 10,900 |
| a source, 4 tables, 4 checks | 30 | 97 | 41,520 | 12,914 |
| an output, 1 view, 2 checks | 11 | 37 | 14,391 | 5,099 |
| an output, 2 views, 2 checks | 13 | 50 | 20,258 | 6,279 |

About 170 characters of each row are column names and empty fields. On a lake with 30 million rows (six sources
with 189 tables, one output with 380 views and 73 checks), before and after, one call each:

| Call | Before | After |
|---|---|---|
| contract of a source with 22 tables and 4 checks | 76 ms, too large to return | 80 ms, 20,869 characters |
| contract of the output | 147 ms, too large to return | 149 ms, too large to return: 1,370 rows, about 320,000 characters |
| contract of one view of the output | not measured | 145 ms, 1,946 characters |
| `gloss.checks` of the output, now with the latest result of each check | 21 ms | 22 ms |

Keeping the results of the checks of a call in memory costs about 5 ms on a call that runs a check. Storing them in
the lake, which was built first and removed, cost about 11 ms and one more snapshot per call. Medians of 12 calls,
each series run twice, the three binaries in turn on the same lake:

| Call | Before | Kept in memory | Stored in the lake |
|---|---|---|---|
| replace a check on a view over 30 million rows | 282 and 286 ms | 288 and 290 ms | 296 and 294 ms |
| replace a check on a small view | 152 and 154 ms | 155 and 156 ms | 159 and 160 ms |
| a comment on a column (runs no check) | 136 and 138 ms | 138 and 140 ms | 138 and 140 ms |

The server ran every check when it opened the lake. On this lake (97 checks) the time from the start of the process
to the first answer went from about 330 ms to about 1,800 ms.

The result of a check computed when it is read and kept under the check and the snapshot (22 December 2026), in
place of the results kept by the write path. The same lake, medians, the build before against this one:

| Call | Results kept by the write path | Computed at the read |
|---|---|---|
| `gloss.checks` of a source with 4 checks, first read at a new snapshot | 17 ms | 61 ms |
| `gloss.checks` of the output with 73 checks, first read at a new snapshot | 18 ms | 1,507 ms |
| `gloss.contract` of that source, first read at a new snapshot | 46 ms | 85 ms |
| `gloss.contract` of the output, first read at a new snapshot | 48 ms | 1,200 ms |
| each of these reads again at the same snapshot | as above | 18, 19, 48 and 49 ms |
| the terms of one view of the output from `gloss.contract`, first read at a new snapshot (runs no check) | 47 ms | 47 ms |
| start of the process until the first answer | 1,780 to 1,970 ms | 320 ms |
| replace a check on a view over 30 million rows | 286 to 288 ms | 292 ms |
| a comment on a column | 122 ms | 124 ms |
| a load of a source with 40 checks on a table of 2 million rows (the checks now run side by side) | 470 ms | 409 ms |
| `gloss.checks` of that source, first read after the load | 17 ms | 18 ms |
| `gloss.checks` of that source, first read after a comment | 17 ms | 101 ms |

Nine of the 73 checks of the output take more than 50 ms each on the views over 30 million rows. Running the 73
checks side by side takes about 1.2 s against 1.6 s one after another: DuckDB already uses every core for one check.

The metadata of a schema (`gloss._lib.facts`) is read once per contract read and once per write (21 December 2026).
Before, a contract read computed it three times (for the terms, for the keys and for the terms that are not recorded)
and a write twice; it also listed all functions of DuckDB to find the rule macros (7 ms). On the same lake, medians of
15 reads and 12 writes, each series run twice:

| Call | Before | After |
|---|---|---|
| contract of a source with 22 tables | 77 and 77 ms | 47 and 47 ms |
| contract of one view of the output with 380 views | 77 and 78 ms | 47 and 47 ms |
| `gloss.checks` of the output | 20 and 20 ms | 18 and 18 ms |
| a comment on a column | 133 and 133 ms | 113 and 114 ms |
| replace a check on a small view | 149 and 149 ms | 129 and 130 ms |

Measured and not built: a prepared statement saves 4 to 7% of these reads (17.7 to 16.5 ms for the metadata of the
output, 74.6 to 71.6 ms for a contract), because the time is execution and not planning. Converting a result to JSON
costs about 2 ms for 31,000 characters, so reading results as Arrow would save at most that.

Reading the contract runs no check. Asking a question on that schema takes 23 ms. It took 16 ms before the
result reported whether the subject of the question matches an object.

A load of a source with `full` delivery, one table of 300,000 rows and six columns (the same day): 210 ms when the
delivery equals the table (194 ms when the load merged by the key), and 245 ms when one row in a hundred changed,
one row was removed and one row was added (239 ms). The first load takes 453 ms (442 ms).

| Writing call | Before | Now |
|---|---|---|
| one row inserted into a metadata table (a remark) | 528 ms | 24 ms |
| a new view on an output | 1,344 ms | 246 ms |
| metadata on a column of an output | 3,208 ms | 163 ms |
| metadata on a column of a source table | 1,318 ms | 219 ms |
| ten rows inserted into a source table | 1,042 ms | 2,980 ms |
| a load of all six sources (143 tables) | 9.2 s | 11.9 s |
| the 19 calls that build this lake | 24.2 s | 15.9 s |

The two calls that became slower run more checks than before, by design. They run every check that reads a table
whose rows changed, directly or through other views (20 checks after the ten rows). Before, only the checks that
name the table ran (2 checks). One of the 20 checks takes 0.7 s.

On a generated lake of 10,000 views in ten layers (a spike, 10 December): building the edges of the dependency
graph takes 83 ms, and reading everything that depends on one table (2,661 views) takes 3 ms. DuckDB binds a view
that is ten layers deep in 44 ms and the 500 views of one schema in 2 s. The server therefore takes about a minute
to start on such a lake, and a changed column that 2,661 views depend on costs about 2.7 s, once, on one
connection. The lead accepted this as a rare case (10 December).

## The stack

| Crate | Version | Purpose |
|---|---|---|
| `tracing`, `tracing-subscriber` | 0.1.44, 0.3.23 | spans and events in the code; JSON lines on stdout |
| `tracing-opentelemetry` | 0.34.0 | converts spans to traces; its metrics layer |
| `opentelemetry`, `opentelemetry_sdk`, `opentelemetry-otlp` | 0.33.1 | export over OTLP |
| `opentelemetry-appender-tracing` | 0.33.1 | converts events to logs with the trace id |

The server exports telemetry only if `OTEL_EXPORTER_OTLP_ENDPOINT` is set. Without it, the server only writes JSON
lines to stdout. The server accepts the `traceparent` header of a client, so the trace of an agent continues in
the server. The server writes no file of its own per call.

## Limitations

1. The stack has not been run on this design. The earlier product ran it without metrics.
2. The cost of telemetry per call has not been measured.
3. `actor` on a span is a name. Sending telemetry to an external service is the operator's decision, and the
   documentation for operators must say so.

## Decided by the lead

1. Telemetry contains no statement text. Storing the statements of an agent, to trace how it reached a result, is
   a separate design for later (tracked as an issue).
2. Metrics: initially only the number of calls and their duration.
