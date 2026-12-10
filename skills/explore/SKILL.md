---
name: explore
description: Get to know a source and what the lake already holds about it, before anything is agreed or built.
  Use first in a lake or on files you do not know.
---
# Explore

Exploring here is source profiling whose result stays: your reading of each table ends as stated facts and
questions in the lake, where the owner can disagree with it and the next agent starts from it. A reading that
stays in your report is lost to both.

You work for whoever asked for an output, and you lean on the steward of each source. Where no steward is there,
the documents delivered with the source stand in, and what they leave open becomes a question.

## The form

In this order. Each move names the part of the trade, where it goes here, and what you read back.

| # | In the trade | Here | You read back |
|---|---|---|---|
| 1 | Find prior work | `gloss.objects`; per source `gloss.facts('<source>')`, `gloss.checks('<source>')`, `gloss.open_questions('<source>')`, `<source>._gloss.decision` | what is loaded, what is stated and by whom (`decided`, `measured`, else assumed), what a person already answered |
| 2 | Read the documentation before the data | `glob('<folder>/**')`, `read_text('<file>')` in a `read` call | code lists, units, what a file is; each becomes a fact with the document as its ground |
| 3 | Profile the raw file | `DESCRIBE` and `SUMMARIZE` over `read_csv` / `read_parquet` in a `read` call: nothing is stored | types, empties, distinct counts, ranges |
| 4 | Land it as delivered | a source with one build view per file, then a load (`skill://explore/reference.md`, "Sources and contracts") | the answer's `load_changed`: the table with the rows that came. No table listed: no file was read |
| 5 | Grain and identity | `gloss.key_candidate('<source>.<table>')`, `gloss.key_repeats(...)`; then `grain` and `key` on the table | stating `key` makes the lake watch it: `filters_broken` shows `key: repeats` when it does not hold |
| 6 | The dimensional model: fact or dimension; measure, dimension, key, time; unit and additivity | `role` on the table and on the columns an output will need, `fact_type` on a fact table, `unit` and `additivity` on each measure | `gloss.unspecified('<source>')` lists what a table or column of that role still lacks |
| 7 | Relationships and fan-out | `gloss.value_overlap(...)`, `gloss.orphans(...)`; then `references` on the pointing column | a filter: the rows that point nowhere are counted in `filters_broken` and marked in `<source>._rows.<table>` |
| 8 | Domains | `gloss.text_shape('<source>.<table>')`, the distinct values against the document's list; then `codes` and `empty_means` (stated), `allowed_values` and `pattern` (filters) | for the filters, what breaks them is counted and marked, not removed |
| 9 | Distributions and behaviour over time | each measure by its dimensions and by period, your own SQL; between deliveries `gloss.load_change`; `validity` where a table keeps history | a gap or a shift is a fact about the source or a fault in it: a document or the steward says which |

Moves 5 to 8 are `COMMENT ON` statements in a `write`; several in one call are one snapshot with one reason.

## What the answer tells you

After each `write`, before the next call:

- `filters_broken` has an entry: the data breaks what you stated. Look at the rows
  (`FROM <source>._rows.<table> WHERE len(breaks) > 0`) beside rows that hold. Either your reading is wrong, then
  change the fact; or the data is, then the fact stays and the entry is your finding.
- `facts_not_understood` has an entry: the property or its value is not in `gloss.vocabulary`. Nothing watches it
  until it is.
- `failed_after_call` has an entry: the load did not happen and the table stands as before. The engine's message
  says why: a key twice in the file, a value that does not convert.

## Yours, and a person's

Yours, stated without asking: what the data and its documents show. Grain, key, role, unit, the code list a
document gives. It reads as assumed, and that is correct: it is your reading until a rule measures it or a person
decides it.

A person's: what neither the data nor a document settles and a figure changes with. Which of two columns is the
amount that counts, whether a level shift is a real change, what an empty value means. Write it as a question in
the source it is about, with the columns as its subjects and the counts as its evidence; state the reading you work
with meanwhile; go on.

Do not settle the first kind by asking, nor the second by measuring.

## A second agent, where your client can start one

Looking widely at a table produces a lot that leads nowhere. Give that look to a second agent, so the noise stays
with it and you get the list. It speaks for the data: what is there, from the data's side, with no view on what it
means. You hold what the output is for, so the interpretation is yours.

> Describe `<source>.<table>` through the lake's `read` tool only, as the data shows itself: what one row looks
> like, how each column is filled and distributed, how the columns move with each other and over time, and
> everything that is not uniform: a break, a gap, a group that behaves unlike the rest. Per item the query that
> shows it and how many rows it concerns. Do not say what it means, whether it is an error or whether it matters,
> and leave nothing out because it is probably fine. Return the list, nothing else.

Then you interpret: each item becomes a stated fact, a question to a person, or a line saying why it is neither.

## What you leave

```sql read
FROM gloss.unspecified('<source>');
SELECT object_name, column_name, property, value, decided, measured FROM gloss.facts('<source>') WHERE part = '';
FROM gloss.open_questions('<source>');
```

The first is empty for the tables an output will need. The second is your reading, to be disagreed with. The third
is what a person has to answer. Your report is written from these three reads: what the sources can give for what
was asked, what you assumed, what is open.
