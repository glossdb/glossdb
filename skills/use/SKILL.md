---
name: use
description: Work with an output that stands - compute a figure, analyse, compare periods, answer how a number
  came about and whether to rely on it. Use for any question about the data in an output, and for an auditor's
  question about its record.
---
# Use

Using is the frequent, light work: someone has a question and an output answers it. The output has a contract,
and the contract is what makes your figure mean something: what one row is, what can be summed, in which unit,
which rows were left out and by whose decision, what is red today. Read that before you compute. You mostly
change nothing: `read` calls.

You work for a reader who wants a figure or asks whether to rely on one, or for an auditor who asks how it came
about. They decide what is good enough.

It is done when the person has the figure or the record, and with it what it rests on and where that ends.

## How the work goes

**Before you compute:** what one row of the view is, which columns are measures and how they add up, the units,
the codes. A sum over a column that does not add up, or a count at the wrong grain, is the common wrong answer,
and the contract says both.

**How the output stands now:** whether its owner accepted it, which rules find rows, what is open. A figure from
an output with a red check on the column you sum is still a figure; say what the check finds.

**Compute, and say what the figure rests on:** which terms are decided, which measured, which an agent's reading.

**A figure someone will read again** is not a query in a conversation: it is a view of an output, with its
contract (`contract`).

**A doubt** about a value is a question in the lake, in the schema it is about, with the rows that show it. That
is the one thing this work writes.

## Where it goes here

| Part of the work | Here | What the lake answers |
|---|---|---|
| What the output is | `gloss.facts('<output>')`: `grain`, `key`, per column `description`, `role`, `unit`, `additivity`, `codes` | what one row is, what can be summed and how |
| How it stands | `gloss.contract('<output>')`, `gloss.open_questions('<output>')` | accepted or draft, changed since, what waits for a person |
| What finds rows now | `gloss.checks('<output>')`: run each check's `sql`; per table `SELECT unnest(breaks), count(*) FROM <schema>._rows.<table> GROUP BY 1` | the rows each check finds, and per filter the rows that break it |
| What was left out | `SELECT unnest(left_out), count(*) FROM <source>._rows.<table> GROUP BY 1` | the rows not in the output, by rule |
| The figure | your SQL over `<output>.<view>` in a `read` | nothing is stored |
| By category and over time | `gloss.slices('<output>.<view>', per := <period>, measure := <measure>)` | each category's members by period, with rows and the measure's sum |
| The figure as it stood | the same over `<output>.<view> AT (VERSION => <snapshot_id>)`; `lake.snapshots()` for the snapshot of a date | the view's definition of then, on the tables as of then |
| A doubt | a row in `<schema>._gloss.question` with `subjects` and the rows as `evidence`, in a `write` | it is before the owner with the next `ask` |

## How a figure came about

| What is asked | Here | What the lake answers |
|---|---|---|
| What a figure is made from | `gloss.upstream('<output>', '<view>')`; `gloss.column_lineage('<output>', '<view>')` | per output column the source columns in its value (`basis` `value`) and those that decide its rows (`rows`). `not read` names a view the trace does not follow, and why: read that view's text (`duckdb_views()`, `sql`) |
| How it is computed | the view's text, for each view on the way | a number or a condition written there and stated nowhere is a rule nobody stated |
| What is claimed, and on what basis | `gloss.facts('<schema>')` for the output and each schema upstream: `decided`, or in `measured`, else assumed; `author`, `reason`, `snapshot_id` | who stated each, why, since when |
| What a person approved | `facts->>'decision'` in `gloss.facts`, then `<schema>._gloss.decision` with its question; `gloss.contract('<output>')` | what they were asked and answered; who accepted the contract, and `changed_since` |
| What watches it | `gloss.checks('<output>')`: each check's rule, and the `sql` that counts what it finds; the row views `<schema>._rows.<table>`: `breaks`, `left_out` | the rules there are; run, what each finds now and what was left out by which rule |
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

- The grain of what you computed: the read that shows one row per what.
- Each measure you summed or averaged: its `additivity` and `unit` as stated, or that neither is stated.
- The rules that find rows on what you read: named with their counts.
- Each statement of yours has the read it is from.
- What an agent assumed, what a rule measures and what a person decided are kept apart.
- What the lake does not hold is said.

## How you answer

The figure first, then what it rests on: who decided or assumed which term, what is red, what was left out. For
a question about the record: one statement per fact, finding or open item, each with its value, who, why, since
when, and the read it is from. What you took from a view's text or from the data, and not from a stated fact,
is weaker: mark it.
