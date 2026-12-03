---
name: audit
description: Answer from the lake alone how a table's values came about - which assumptions are in them, who stated each and why, what a person decided, which checks are not green, what is open. Use for questions of an auditor, a reviewer or an owner before signing. Reads only.
---

# Audit

Change nothing. Answer from what the lake holds, and say for every
statement where you took it from.

## Start from lineage

The list of stated facts does not say which values a fact reaches.
Lineage does: for every column, the columns and the stated facts in
it, through every view and macro between. The first read of "Reading
what the lake knows" in `doc://glossdb/reference.md` gives every
assumption in a table, with who stated it, why, and whether a person
decided it.

A column that is missing from that read has no stated fact in it: what
shapes it is in its view's query alone. Say so, and read the query
(`SELECT sql FROM duckdb_views() WHERE view_name = '<view>'`).

## The questions an auditor asks, and where the answer is

| Question | Read |
|---|---|
| Which assumptions shape this table? | `gloss.lineage` joined to `gloss.statement` |
| Who stated each, why, since when? | `actor_kind`, `actor`, `reason`, `stated_at` of `gloss.statement` |
| What does each fact rest on: a person's decision, a check that watches it, or an agent's assumption? | `basis` of `gloss.fact_now`; `holds` says whether a watched fact is true of the data now |
| Which did a person decide? | `decision_id` of `gloss.statement`, `gloss.decision` |
| Which checks are not green, how much does each matter, and on which rows? | `severity` and `broken_rows` of `gloss.check_state`, then the check view itself |
| Which checks did nobody test? | `tested` of `gloss.check_state` is `untested`: written in the lake, not one of its own |
| What waits for a person? | `gloss.question_open` |
| How does a contract stand? | `gloss.contract_state`: its terms by what they rest on and those it does not state, its checks not green by severity, its untested checks, what is not green on the tables it is built from, its open questions. Report the facts side by side; do not sum them into a verdict |
| What did an agent assume, what depends on it, and was it asked? | `gloss.assumption` |
| Which columns of an output does no check cover? | `gloss.column_without_check` |
| What did a change move? | `gloss.drift`, `gloss.decision_effect` |
| Who approved what, and as of when? | `gloss.approval` |
| How was it at an earlier time? | `<table> AT (VERSION => <snapshot>)`, `lake.snapshots()` |

## How to answer

- One statement per assumption, finding or open question, each with
  its value, who, why, since when, and the table and row you read it
  from.
- Tell apart what an agent assumed from what a person decided.
- Say what the lake does not hold. An answer taken from a query's text
  or from the data is weaker than one from a stated fact: mark it.
