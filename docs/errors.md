# What a caller receives: error codes, results and the served text

This page follows the design in `ARCHITECTURE.md`. It cites two sources of evidence:

- **The spike run**: the scripted run of the spike that tested the design (18 scenarios, DuckDB 2.0.1,
  2026-12-06). "Scenario n" refers to a scenario of this run.
- **The December runs**: the 130 agent transcripts of the earlier evaluation (291 failed calls, 649 committed
  calls). They ran on the product as it was then. They show which errors agents received and what the agents did
  next. They do not show this design in use.

## 1. Error codes: five, one for each next action

| Code | HTTP | Who receives it | Next action |
|---|---|---|---|
| `statement` | 422 | agent | Correct the statement using the message. The call committed nothing. The message is DuckDB's error message, except in three cases. A view reads a lake object without its schema: one fixed sentence follows DuckDB's message. A macro has the name of a DuckDB function: the message gives the name and the correction. A result is too large: the message says so, and says to paginate or to reduce the result. `engine_error_kind` is empty in the last two cases |
| `busy` | 503 | client | Send the call again. No connection of the pool became available within the wait time, another write did not end within it, or the server is shutting down. No part of the call ran |
| `deadline` | 504 | client, agent | Send less work in one call. The call committed nothing |
| `internal` | 500 | operator | Read the log |
| `gone` | log only | operator | None: the caller disconnected |

The server fails a call on three rules of its own (`ARCHITECTURE.md`): a view or macro must schema-qualify the lake
objects it reads; a macro must not have the name of a DuckDB function; a result that is too large is not returned.
After such a failure the agent's next action is the same as after a DuckDB error, so these rules have no code of
their own. The spike has the five codes. It has no HTTP interface, so the HTTP column is the intended status.
DuckDB's error kind (`QueryBinder`, `InputInvalid`) is a field next to the code.

## 2. Results (field names as in the spike; each name says what the field contains)

| A failed call | |
|---|---|
| `code` | the next action: `statement`, `busy`, `deadline`, `internal` |
| `engine_error_kind` | DuckDB's error kind (`QueryBinder`, `InputInvalid`) |
| `message` | DuckDB's complete error message, with `LINE` and the caret (December runs: after 130 of 155 DuckDB errors, the agent's next call succeeded with this message alone) |
| `statement_number` | the number of the statement that failed, counted from 1 (December runs: 104 of 291 failures occurred in statement 2 or later) |

| A committed writing call | |
|---|---|
| `snapshot_id` | the snapshot that the call committed. Use it to read the lake as of this call, and to check after a timeout whether the call was committed |
| `rows_changed` | each statement that changed rows: `statement` (counted from 1), `rows` |
| `state_after_call` | the current state of the objects the call changed. It is computed at query time and not stored. Seven lists: |
| `.load_changed` | each table the server loaded, because a load was requested or because its build view was created or replaced. The values come from DuckLake's change feed: `table`, `rows_added`, `rows_removed`, `rows_changed`, `columns_changed` (per column, the number of changed rows that differ in it; where the table has a stated key, a removed and an added row with the same key are one changed row, so a `full` delivery reports a row that differs as changed; without a stated key it is one row removed and one row added), `rows_rejected` (the lines the reader skipped, if the build view reads with `store_rejects = true`), and, if rows were added, `query`: a statement that compares the added rows with the rows that were already in the table. A table whose load failed reports no rows added or removed, and `failed_after_call` lists it |
| `.tables` | each table whose rows the call changed, including the tables of a load, and each view that depends on such a table, with all its rows read: `table`, `rows`, `rules_defined` (the number of rules defined on it), or `error` if DuckDB cannot compute one of its values |
| `.checks` | each check the call created or replaced, and each check that reads, directly or through other views, a table whose rows the call changed or a view the call replaced: `check`, `rows_found` or `error` |
| `.rules_violated` | per table and rule that rows violate, for a table whose rows changed or on which a rule or a key was defined: `table`, `rule`, `rows`, and `leaves_out` (true if the rule is listed in `leave_out`, so the row view marks these rows as left out of outputs) |
| `.metadata_invalid` | a metadata property, including one on the schema itself, that `gloss.vocabulary` does not define or whose value has the wrong JSON type; and a question the call asked whose subject matches no object: `object`, `problem` |
| `.not_stated` | the terms the contract does not state yet about each table and view the call created, replaced or commented on, and about a schema whose comment it wrote: `object`, `terms`, and `columns` where the terms are missing on columns. Columns with the same terms are one entry |
| `.views_broken` | each view that the call created or changed, or that depends on an object the call changed, and that DuckDB can no longer bind: `view`, `error` |
| `failed_after_call` | the work that the server could not complete after the call, for the sources and outputs the call affected: a load that failed, a load that found no file, a row view that DuckDB rejected, each with `error`. A failure of an earlier call that is still current is returned by `gloss.results('<schema>')`. A check that DuckDB rejects is in `.checks` and `.views_broken`, not here |

A reading call returns `results`: per statement, all its rows. A result that is too large is an error with the code
`statement`: paginate with `ORDER BY`, `LIMIT` and `OFFSET`, or reduce the result. The room is that of the call. When
the statements before it took a part of it, the message says that the results are too large together: the statement
goes in a call of its own.

## 3. What replaced the earlier rejections (December runs: the server itself caused 136 of the 291 failures)

| Rejected then | Count | Now |
|---|---|---|
| a temporary table or view, a file read outside a load, a direct write to a table that the server loads | 35 | the statement runs (a temporary table: scenario 11; the other two were not run) |
| a comment that is not JSON, or JSON in the wrong format | 36 | a comment in plain text is read as a description (scenario 17); a misspelt property and a value of the wrong type are reported in `state_after_call` of the same call (scenario 17) |
| metadata that a person set, changed by an agent | 16 | the change is applied; the lake keeps both versions, each with its author and reason. Who may change it is a matter of access control, which is designed later |
| a view, check or load that cannot run | 14 | reported in `state_after_call` (a dropped column: scenario 8) or in `failed_after_call` (a patch that contains a key more than once, a value that cannot be converted to the type of its column, a `full` delivery without a column of the table; every table of that delivery is listed, and none of them changed) |
| a name that does not exist | 8 | DuckDB's error, with the code `statement` (scenarios 7 and 11) |
| a call without a reason | 8 | open, see the decisions below |

## 4. The served text

Every session loads the instructions (`crates/server/src/instructions.md`). The reference
(`crates/server/src/reference.md`) has the SQL for each object and the format of each result. The table
`gloss.reads` lists the views and macros of the lake. The table `gloss.vocabulary` lists the metadata properties.
The user starts a build with the skill `skills/build/SKILL.md`, the load of a later delivery with
`skills/delivery/SKILL.md`, and a review with `skills/review/SKILL.md`.

## By design: fail fast

An invalid state is reported at the earliest point, to the caller who can act on it, with DuckDB's own error
message. No default value and no special case hides any of the following.

1. A DuckDB error fails the whole call. The call commits nothing.
2. A rule value that cannot be converted makes the row view fail. Every view that reads the row view fails with
   it, including the views of an output, until the value is corrected. The call that set the value receives the
   error in `state_after_call`. Other readers receive DuckDB's error.
3. A view that reads a dropped or renamed column fails for every reader. It is listed in `views_broken` of the call
   that dropped or renamed the column.
4. A load that fails leaves the table unchanged and is listed in `failed_after_call`. The same applies when a
   delivery no longer matches its table: a value cannot be converted to the type of its column, a `full` delivery has no column that the
   table has, or the key names a column that the table does not have (DuckDB's `Binder Error`). All failures after one call are stored in one
   snapshot. A call is committed when its own transaction is committed. Work that the server could not complete
   afterwards, because of the deadline or a DuckDB error, is also listed in `failed_after_call`, with the kind
   `after the call`. A later call does not repeat this work: request the load again, or state the rule again.
5. DuckDB rejects a write in a reading call.
6. One deliberate exception: a comment in plain text is read as a description. A comment is by nature a
   description. Without the exception, such a comment made every read of the metadata fail (observed in the spike
   run), so one caller's comment affected every caller.

## Open

1. No agent has used this design: the spike run is scripted. The figures of the December runs show what agents did
   with the earlier results.
2. `state_after_call` runs every check that reads a table whose rows the call changed. This has not been measured
   on large tables.
3. Postponed, each as an issue: who may change metadata that a person set (access control); validating the format
   of a metadata value inside an object or a list.

## Decided by the lead

1. One tool and one route run SQL. A call with a reason is a writing call: its snapshot records the author and the
   reason. A call without a reason is a reading call. It runs in a read-only transaction
   (`BEGIN TRANSACTION READ ONLY`), in which DuckDB itself rejects a write to the lake, with the code `statement`.
   A temporary table and `AT (VERSION => n)` work in it (scenario 18). A reading call commits nothing, and the
   server does no work after it. The validation of the format of a metadata value stays as simple as it is.

## Decisions for the lead

1. Five codes, with DuckDB's error kind as a field.
2. The field names of the results as in section 2.
