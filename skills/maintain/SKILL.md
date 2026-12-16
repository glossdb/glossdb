---
name: maintain
description: Keep a source or an output that stands - take the next delivery and say what it changed and what
  no longer holds, or make a change to a view, a rule or a fact and see what it moves. Use when new data arrives
  or something that is built has to be changed.
---
# Maintain

Maintaining is the regular work on what stands: a delivery arrives, or a view, a rule or a reading has to
change. The contracts of the source and the output, and their rules, are the measure, not your first impression of the data. It is done when the
person who relies on the output knows what no longer holds and since when, and who settles it.

You work for the owner of the output, and you lean on the owner of the source.

## How the work goes

**Know what is promised before you run anything.** What the two contracts say, what each term rests on, what is
already open. A rule that a person decided is theirs; one that is assumed may be wrong.

**Run it, and read the answer.** A load, or your change. The answer says what moved: rows that came, went and
changed, rules that break, views that can no longer be computed. That is the test result; nothing else has to
be run for it.

**Hold it against the source's contract first, then the output's.** A rule that breaks on the source is known
before anyone asks why a figure moved.

**Compare with what stood.** The lake keeps every earlier state. What a delivery brought is set against what
was there; a figure is read now and as of an earlier snapshot.

**Tell apart what you see.** A rule that breaks is the data against a decision, or the data against an
assumption, or a source that changed. Which it is decides who settles it. A delivery that changed nothing where
it should have is a finding too.

**Turn an incident into something that watches.** What the data can show becomes a check, measured from now on
and readable at any earlier snapshot. What a person settles becomes a question. What nobody can know yet stays
open, with what would show it.

## Where it goes here

| Part of the trade | Here | What the lake answers |
|---|---|---|
| The expectations | `gloss.contract('<output>')`, `gloss.checks`, `gloss.facts`, `gloss.open_questions` for the output and the source | what is promised and what each rule rests on: `decided`, `measured`, else assumed |
| The run | `INSERT INTO <source>._gloss.load VALUES ('<a note on this delivery>')` | `load_changed`: per table the rows that came, went and changed, and `rows_rejected`. `failed_after_call`: the engine stopped it and the table stands as before |
| The test results | the same answer: `checks`, `filters_broken`, `views_broken`, each view above a changed table read to the end | what was promised and does not hold on this delivery |
| Lines a reader left out | `gloss.rejected('<source>')`, where the build view reads with `store_rejects = true` | the file, the line as it stood, the reason |
| Schema drift | a new column in a file is added by the load; `gloss.broken_views('<schema>')` for a column that went | which views name what is gone |
| Data drift | the `read` statement in `load_changed` (`gloss.load_change`); a measure by its dimensions and period, now and `AT (VERSION => <snapshot_id>)` | what came against what stood. Nothing in it is marked wrong |
| Before a change | `gloss.column_impact('<schema>', '<table>', '<column>')`, `gloss.downstream` | which output columns are made from it, whose rows it decides, what watches it |
| The change | the view, the fact or the rule, in a `write` with its reason | the answer, as above: what your change moved |
| What is done about a finding | a question with the check in its `subjects` and a `form` with the field `resolution`; then `ask` | `<schema>._gloss.decision`: the person's choice in `value`. The check stays red while it finds rows |
| An incident kept | a check in `<schema>._checks`; a question; a stated fact for what you assume meanwhile | measured at every delivery from now on |

## Stop and confirm

**Before you say a delivery is good**
- Each table the delivery should have changed did change: `load_changed`, by table.
- No `failed_after_call`; no lines rejected, or you read them.
- Every check and filter of the source and of the output: holds, or breaks with the rows you looked at.
- Each view above the changed tables was read to the end without an `error`.
- The measures the owner reads, by period: against the delivery before.

**Before you change what a person relies on**
- What reads the thing you change: `gloss.column_impact` or `gloss.downstream`.
- Whether a person decided it: `decided` in `gloss.facts`. Then the change is theirs to make.
- After it: the answer's `views_broken` is empty, and the rules that held before still hold or you say which do not.

## Yours, and a person's

Yours: loading, reading the state, the change you were asked for, and the engineer's judgement whether this is
what a delivery of this source should be.

A person's: the owner of the source says what it recorded; the owner of the output says what it means there, how bad it
is and whether to go on relying on it. Never yours: a rule changed so that it turns green, a decision overruled,
rows dropped so that a delivery fits, a build view loosened to get a file in. A contract stays accepted while its
checks are red; that is its use.

## A second agent, where your client can start one

For the comparison nobody wrote a rule for. It speaks for the data:

> Describe, through the lake's `read` tool only, how `<source>.<table>` differs between
> `AT (VERSION => <before>)` and now: rows by each dimension and period, how each column is filled and
> distributed, how the measures moved. Per difference the query and the number of rows. Do not say what it means or
> whether it is expected. Return the list.

You know how the source delivers, so you interpret: expected, a fact to state, a check to add, or a question.

## What you leave

```sql read
FROM gloss.contract('<source>'); FROM gloss.contract('<output>'); FROM gloss.checks('<source>'); FROM gloss.checks('<output>');
FROM gloss.open_questions('<source>'); FROM gloss.open_questions('<output>');
```

A short report for the owner, in this order: what does not hold and since when, each with who settles it; what
you assumed meanwhile; what holds.
