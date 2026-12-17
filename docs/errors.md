# What an agent receives: codes, the answers, the served context

On the design of `ARCHITECTURE.md`. "Run" = the walk of the spike the design was tried in (
18 scenarios, DuckDB 2.0.1, 2026-12-06). "Runs of December" = the 130 agent transcripts
of the earlier evaluation (291 failed calls, 649 committed), which ran on the product of
then; they show what agents met and did next, not this design in use.

## 1. The codes: five, one per next move

| Code | HTTP | Who meets it | What they do next |
|---|---|---|---|
| `statement` | 422 | agent | rewrites the statement from the message; nothing of the call was stored. The message is the engine's; for a view that names something of the lake without its schema, with one fixed sentence under it; or, for a macro with the name of an engine function, that name and what to do, and `engine_error_kind` is then empty |
| `busy` | 503 | client | sends it again: no connection of the pool was free within the wait, or the server stops; nothing of the call ran |
| `deadline` | 504 | client, agent | sends less in one call; nothing was stored |
| `internal` | 500 | operator | reads the log |
| `gone` | log only | operator | nothing: the caller left |

One rule of ours refuses: a view or a macro names what it reads of the lake with its schema, and a macro does not have the
name of an engine function (`ARCHITECTURE.md`). The agent's next move is the same as on an
engine error, so it is no code of its own. The spike has the five codes; it has no HTTP
interface, so the status column is a position. The engine's own kind (`QueryBinder`, `InputInvalid`)
is a field beside the code.

## 2. The answers (names as in the spike, each says what it returns)

| A failed call | |
|---|---|
| `code` | the move: `statement`, `busy`, `deadline`, `internal` |
| `engine_error_kind` | DuckDB's kind (`QueryBinder`, `InputInvalid`) |
| `message` | the engine's text whole, with `LINE` and caret (December: 130 of 155 engine errors were followed by a good call on that text alone) |
| `statement_number` | which statement of the call stopped it, from 1 (December: 104 of 291 failures were in statement 2 or later) |

| A committed writing call | |
|---|---|
| `snapshot_id` | the snapshot the call committed: to read the lake as of this call, and to check after a time-out whether it landed |
| `rows_changed` | each statement that changed rows: `statement` (from 1), `rows` |
| `state_after_call` | computed now, not stored, for what the call changed. Six lists: |
| `.load_changed` | each table of a source the call asked a load for, from DuckLake's change feed: `table`, `rows_came`, `rows_went`, `rows_changed`, `columns_changed` (per column, the changed rows that differ in it), `rows_rejected` (the lines the reader left out, where the build view reads with `store_rejects = true`), and `read` where rows came: the statement that sets them against the rows that stood |
| `.tables` | each table whose rows the call changed, a load's tables among them, and each view above one, read to the end: `table`, `rows`, `filters_stated`, or `error` when the engine cannot compute a value of it |
| `.checks` | each check the call created or replaced, and each that reads a table whose rows it changed or a view it replaced, through any views between: `check`, `rows_found` or `error` |
| `.filters_broken` | per table and stated filter that rows break, where rows changed or a filter or key was stated: `table`, `filter`, `rows` |
| `.facts_not_understood` | a stated fact whose property is not in the vocabulary (`gloss.vocabulary`) or whose value has the wrong type: `on`, `problem` |
| `.views_broken` | every view the call made or changed, or above something it changed, that the engine no longer accepts: `view`, `error` |
| `failed_after_call` | what the server could not do for the sources and outputs it worked on after the call: a load the engine stopped, a row view it refused, with `error`. A failure that still stands from an earlier call is read with `gloss.results('<schema>')` |

A reading call answers with `results`: per statement, its rows.

## 3. What became of the old refusals (December: 136 of the 291 failures were ours)

| Then refused | Met | Now |
|---|---|---|
| a temporary table or view, a file outside a load, a kept table written by hand | 35 | the statement runs (a temporary table: walk 11; the other two not run) |
| a comment that is not JSON, or of the wrong shape | 36 | a comment in plain words is a description (walk 17); a property that is misspelt and a value of the wrong type are named in `state_after_call` of the same call (walk 17) |
| a fact a person stated, changed by an agent | 16 | it is changed; the lake keeps both, with who and why. Who may is access control, later |
| a view, check or load that cannot run | 14 | in `state_after_call` (a dropped column: walk 8) or in `failed_after_call` (a key repeated in a delivery: walk 9) |
| a name that does not exist | 8 | the engine's error, `statement` (walk 7 and 11) |
| a call without a reason | 8 | open, see decisions |

## 4. The served context: what one page tells an agent

1. A source and a contract are each a schema. `_build` holds the views that fill tables,
   `_checks` the checks, `_gloss` what the lake keeps about this schema (its comment,
   loads, questions); the server adds `_gloss` with the schema. Tables are where a
   source's files land; a contract is a view.
2. A call reads or writes. A writing call is SQL with who and why, one transaction;
   an engine error stops all of it. A reading call cannot change the lake.
   An answer longer than a client shows ends early: `cut` has the rows there are and, in `rest`, the
   statement that reads on. A result kept is gone after 50 newer ones and when the server stops:
   `gloss_kept.r<number>` does not exist then; send your statement again.
3. What you know about a table or column is a JSON comment on it. The properties and
   the types of their values are in `gloss.vocabulary`; add a row for a new one. The filters:
   `required`, `allowed_values`, `minimum`, `maximum`, `pattern`. Each table has a row
   view, `<schema>._rows.<table>`, with the filters each row breaks.
4. A check is a view in `_checks` with a `check` comment; its rows are what is wrong.
   Run its query before you add it.
5. A load is asked for with `INSERT INTO <source>._gloss.load`. Changing a build view rebuilds its
   table at once.
6. Nothing about the data is cached. The state is the query: now, or as of a snapshot
   (`FROM erp.item i AT (VERSION => 20)`: the alias comes before `AT`). The answer to a
   writing call shows the state of what you touched; read the rest when you need it.
7. The reads. Each takes the source or output it is about: `gloss.facts('<schema>')`
   (per table and column what is stated, with who and why, what it rests on, and a `problem` where
   something is not understood), `gloss.checks('<schema>')` (each check and its query),
   `gloss.unspecified('<schema>')`, `gloss.open_questions('<schema>')`,
   `gloss.broken_views('<schema>')`, `gloss.contract('<output>')`,
   `gloss.odcs('<output>')`. By object: `gloss.upstream`, `gloss.downstream`,
   `gloss.column_lineage`, `gloss.column_impact`. Over the lake: `gloss.schemas`,
   `gloss.objects`, `gloss.columns`, `lake.snapshots()`.
8. What only a person knows is a question (`<schema>._gloss.question`), asked in the
   source or output it is about; their answer a decision there.
9. After you connect again, read this page again.

## By design: fail fast and loud

Wrong state is shown at the earliest point, to the one who can act, in the engine's own
words. None of these is softened by a default or a special path.

1. An engine error stops the whole call; nothing of it is stored.
2. A filter value that does not convert fails the row view, and with it every view
   that reads it, also a contract, until it is corrected. The call that stated it gets
   it in `state_after_call`; other readers get the engine's error.
3. A view over a dropped or renamed column fails for everyone who reads it, and is in
   `views_broken` of the call that dropped the column.
4. A load the engine stops leaves the table as it was and is in `failed_after_call`. So does drift between a
   delivery and its table: a value that does not fit the column's type, a stated key with a column the table does not have
   (the engine's `Binder Error`). Everything refused after one call is stored in one snapshot.
   A call is committed once its own transaction is: what the server could not do after it (stopped by the
   deadline, or by the engine) is in `failed_after_call` too, under the kind `after the
   call`, and the next writing call finds that work due.
5. A write in a reading call is stopped by the engine.
6. One deliberate exception: a comment in plain words is taken as a description. A
   comment is a description by its nature; failing every read of facts on it (which is
   what happened before, run) would punish everyone for one caller.

## Open

1. No agent has used this design: the walk is scripted. The numbers of December say
   what agents did with the old answers.
2. `state_after_call` runs every check that reads a table whose rows the call changed. Not timed on large tables.
3. Postponed, as an issue: who may change a fact a person stated (access control);
   checking a fact's shape inside an object or a list.

## Decided by the lead

1. A call either reads or writes, and says which. A writing call carries who and
why; the interface requires both. A reading call carries neither and runs in a
read-only transaction (`BEGIN TRANSACTION READ ONLY`): the engine itself stops a write
to the lake in it, with the code `statement`; a temporary table and `AT (VERSION => n)`
work (walk 18). A reading call commits nothing and
the server does nothing after it. The check of a fact's shape stays as simple as it is.

## Decisions for the lead

1. Five codes, the engine's kind as a field.
2. The names of the answers' parts as in section 2.
