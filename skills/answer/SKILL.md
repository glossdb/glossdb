---
name: answer
description: Answer a question about a figure or a contract from the lake alone - where a value comes from, what
  it rests on, who decided what, how it stood at an earlier date, what a doubt would touch. Use when someone asks
  how a number came about or whether to rely on it.
---
# Answer

Answering is the frequent, light work: someone asks about a figure, and the record is the lake itself. Every
fact, rule, question and decision is a row with its author, reason and snapshot, and everything can be read as it
stood then. You change nothing: `read` calls only. It is done when the person has the record for their question
and knows where the record ends.

You work for a reader who asks whether to rely on a figure, or an auditor who asks how it came about. They decide
what is good enough.

## How the work goes

Take what the question needs and no more. Start from the figure and go down: what it is made from, how that is
written, what is stated about it and on what basis, who decided what, what watches it and what that finds, what
is open. Then say what the lake does not hold.

## Where it goes here

| What is asked | Here | What the lake answers |
|---|---|---|
| What a figure is made from | `gloss.upstream('<contract>', '<output>')`; `gloss.column_lineage('<contract>', '<output>')` | per output column the source columns in its value (`basis` `value`) and those that decide its rows (`rows`). `not read` names a place the trace ends: read that view's text (`duckdb_views()`, `sql`) |
| How it is computed | the view's text, for each view on the way | a number or a condition written there and stated nowhere is a rule nobody stated |
| What is claimed, and on what basis | `gloss.facts('<schema>')` for the contract and each schema upstream: `decided`, `measured`, else assumed; `author`, `reason`, `snapshot_id` | who stated each, why, since when |
| What a person approved | `decision` on a fact, then `<schema>._gloss.decision` with its question; `gloss.contract('<contract>')` | what they were asked and answered; who accepted the contract, and `changed_since` |
| What watches it | `gloss.checks('<contract>')` with each check's `sql`; the row views `<schema>._rows.<table>`: `breaks`, `left_out` | what each rule finds now; what was left out by which rule |
| What is open | `gloss.open_questions('<schema>')` for each schema on the way; `gloss.unspecified`, `gloss.broken_views` | what waits for a person, what nobody stated |
| Who changed what | `lake.snapshots()`: author, message, what changed | the history |
| How it stood then | `AT (VERSION => <snapshot_id>)` on a table, an output, a check or a row view | the figure, its rules and their results as of that snapshot |
| What a doubt touches | `gloss.column_impact('<source>', '<table>', '<column>')` | every output column made from it, every view whose rows it decides |

## Reading the record

- Several source columns for one output column: an expression over them, or one figure from several systems. The
  lineage says where to look; the view's text says what is done.
- A `rows` column is in no value and decides which rows exist. A fault there loses or doubles rows and no figure
  looks wrong.
- That a check reads a column does not mean it would notice a change to it. What a check tests is its view's text.
- No row means what it says, as far as no `not read` stands on the way.

## Stop and confirm, before you answer

- Each statement of yours has the read it is from.
- What an agent assumed, what a rule measures and what a person decided are kept apart.
- What you took from a view's text or from the data, and not from a stated fact, is marked as weaker.
- What the lake does not hold is said.

## How you answer

One statement per fact, finding or open item, each with its value, who, why, since when, and the read it is from.
A doubt of your own about a figure is a question in the lake, in the schema it is about, with the rows that show
it: that is the one thing this work may leave behind, and it is a `write`.
