---
name: audit
description: Answer from the lake alone how an output's figures came about - what they are made from, what is
  stated and by whom, what a person decided, what the rules find, how it was earlier. Use for an auditor's or an
  owner's questions about an existing output.
---
# Audit

Auditing here is tracing a figure back through the record, and the record is the lake itself: every fact, rule,
question and decision is a row with its author, reason and snapshot, and everything can be read as of then. You
change nothing: `read` calls only. You give the record and say where it ends.

You work for an auditor who asks how a figure came about, or a reader who asks whether to rely on it. They decide
what is good enough.

## The form

| # | In the trade | Here | You read back |
|---|---|---|---|
| 1 | Scope: what the figure is made from | `gloss.upstream('<contract>', '<output>')`; `gloss.column_lineage('<contract>', '<output>')` | per output column the source columns in its value (`basis` `value`) and those that decide its rows (`rows`). `not read` names a place the trace ends: read that view's text (`duckdb_views()`, `sql`) |
| 2 | The transformation as written | the view's text, for each view on the way | a number or a condition written there and stated nowhere is a rule nobody stated: say so |
| 3 | Assertions and their basis | `gloss.facts('<schema>')` for the contract and each schema upstream: `decided`, `measured`, else assumed; `author`, `reason`, `snapshot_id` | who stated each, why, since when; `problem` where a fact is not understood |
| 4 | Approvals | `decision` on a fact, then `<schema>._gloss.decision` with its question; `gloss.contract('<contract>')` | what a person was asked and answered; who accepted the contract, and `changed_since` |
| 5 | Controls and their results | `gloss.checks('<contract>')` with each check's `sql`; the row views `<schema>._rows.<table>`: `breaks`, `left_out` | what each rule finds now, and what was left out by which rule. What a check really tests is its view's text |
| 6 | Exceptions and open items | `gloss.open_questions('<schema>')` for each schema on the way; `gloss.unspecified`, `gloss.broken_views` | what waits for a person, what nobody stated |
| 7 | Change history | `lake.snapshots()`: author, message, what changed | who changed what and why |
| 8 | Point-in-time | any of the above `AT (VERSION => <snapshot_id>)`: a table, an output, a check, a row view | the figure, its rules and their results as they stood then |
| 9 | Impact of a doubt | `gloss.column_impact('<source>', '<table>', '<column>')` | every output column made from it, every view whose rows it decides, every check and row view that watches it |

Take the moves the question needs; an audit of one figure rarely needs all nine.

## What the answer tells you

- Several source columns for one output column: an expression over them, or the same figure from several systems.
  The lineage says where to look; the view's text says what is done.
- A `rows` column is in no value and decides which rows exist. A fault there loses or doubles rows and no figure
  looks wrong.
- That a check reads a column does not mean it would notice a change to it.
- No row means what it says: nothing above the table carries the column, as far as no `not read` stands on the way.

## How you answer

One statement per fact, finding or open item, each with its value, who, why, since when, and the read it is from.
Keep apart what an agent assumed, what a rule measures and what a person decided. Say what the lake does not hold.
An answer taken from a view's text or from the data is weaker than one from a stated fact: mark it.
