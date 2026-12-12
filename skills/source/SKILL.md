---
name: source
description: Get to know delivered data and write its contract - what each table is, what one row is, its key,
  what its columns record, the rules it holds, how it arrives. Use when you are handed files or a source you
  have not worked on, and whenever an output needs a part of a source nobody has described yet.
---
# Source

A source is data as it was delivered, landed as it came. Its contract says what the data is: for each table what
one row is and what identifies it, for each column what it records, in what unit, with which codes, and the
rules it holds. You write it, from the data and the documents delivered with it; the owner of the source answers
what neither shows. Every output on this source is built from that contract, and every delivery is held against
it.

It is done, for the part in hand, when an engineer who has the lake and not the files could build on it, and can
see which of its terms the lake measures, which are your reading and which a person decided.

## Two situations, and how to tell

- **You were asked for the source.** Someone wants it described, or several outputs will stand on it. Then go
  through every table, and deep.
- **You were asked for an output** (`contract`). Then describe what that output needs and no more: every table
  it could use at table level, and the columns its views read at column level. The next output extends it.

What was delivered is taken as what was ordered: land every file. The depth of the description is what you
choose.

Two depths:

- **A table:** what it is, what one row is, its key, the period it covers. Cheap, and needed before anyone can
  say what an output can use.
- **A column:** what it records, unit, codes, what empty means, the rules it holds. For the columns an output
  reads, or all of them where the source itself was asked for. A column not described is not checked: say so,
  do not let it read as fine.

## How the work goes

There is no fixed sequence; there is an order the material has. What one row is comes before its key, a key
before a relationship, a relationship before a total that must reconcile.

**Look at values, not at names.** How each column is filled and distributed, by its dimensions and over time.
This data is new to you: what a column of that name usually holds elsewhere is a guess here.

**Write the picture into the lake as you go.** A reading is a fact on the table or column. It reads as assumed.

**Say what should then be true, and let the data answer.** For each reading that matters, the rule that follows
from it: a key that does not repeat, a column always filled, the values a code may take, a reference that finds
its row. The lake measures each at once and at every delivery from then on.

**Change the picture where the data disagrees.** A rule that breaks tells you the reading was wrong (change the
fact, and say why in the call's reason) or the data is at fault (the rule stays red, the rows are your finding).
A picture that survived untouched was probably not tested.

**Ask the owner of the source** what neither the data nor a document settles, late and with the rows that
raise it.

## Where it goes here

| Part of the trade | Here | What the lake answers |
|---|---|---|
| Prior work | `gloss.objects`; `gloss.facts('<source>')`, `gloss.checks`, `gloss.open_questions`, `<source>._gloss.decision` | what is loaded, stated, asked and answered already, and by whom |
| Documents | `glob('<folder>/**')`, `read_text('<file>')` in a `read` | nothing is stored; what a document says becomes a fact with the document named in the reason |
| Profiling a file before it is loaded | `DESCRIBE`, `SUMMARIZE`, your own SQL over `read_csv` / `read_parquet` in a `read` | nothing is stored |
| Landing as delivered | a source schema with `source` and `owner`, one build view per file, a load (reference, "Sources and outputs") | `load_changed`: per table the rows that came. No table listed: no file was read |
| Grain and identity | `gloss.key_candidate`, `gloss.key_repeats`; then `grain` and `key` on the table | `key` is watched: `filters_broken` shows `key: repeats` when it does not hold |
| The dimensional model | `role` on a table and its columns, `fact_type`, `unit` and `additivity` on a measure | `gloss.unspecified('<source>')`: for a table a view of an output reads, what one row is and its role where not stated. It does not list a source's columns |
| Relationships | `gloss.value_overlap`, `gloss.orphans`; then `references` on the pointing column | the rows that point nowhere, in `filters_broken` and marked in `<source>._rows.<table>` |
| Domains | `gloss.text_shape`; `codes` and `empty_means` (stated); `required`, `allowed_values`, `minimum`, `maximum`, `pattern` (rules) | per rule the rows that break it; marked, not removed |
| Rules across rows or tables | a view in `<source>._checks` whose rows are what is wrong, with `rule`, `severity`, `dimension` | `checks` in the answer: the rows each finds, now and at every load |
| What only its owner knows | a row in `<source>._gloss.question` with its `subjects`, the `evidence` and a `form`; then `ask` | `<source>._gloss.decision`; a fact that rests on it names it: `"decision": "<question id>"` |
| The contract as it stands | `gloss.contract('<source>')`; `gloss.odcs('<source>')` | terms decided, measured and assumed, checks, open questions; `status` `active` once its owner accepted it in the card `ask` shows |

Which columns an output reads, and which of them the contract does not describe yet:

```sql read
SELECT l.in_object, l.in_column
FROM gloss.column_lineage('<output>', '<view>') l
LEFT JOIN (SELECT DISTINCT object_name, column_name FROM gloss.facts('<source>') WHERE part = '' AND property = 'description') f
  ON f.object_name = l.in_object AND f.column_name = l.in_column
WHERE l.in_schema = '<source>' AND l.in_part = '' AND l.in_column <> '' AND f.column_name IS NULL
GROUP BY ALL;
```

## Stop and confirm

Each item is answered with the read you ran and what it returned.

**Before a table is built on**
- What one row is: the rows you looked at that show it.
- Its key: stated, and `filters_broken` shows no `key: repeats`, or shows them and you looked at those rows.
- The period and the members it covers: counted by period and by member, not in total.
- Each link to another table: the values of one found in the other, measured both ways.

**Before a column is built on**
- What it records: from a document, or from the values you looked at.
- A measure: its unit, from a document or the values; where neither says, it is a question.
- A code: the distinct values you saw, against the list a document gives.
- Empty values: how many, and what an empty one means.

**Before you put the contract before its owner**
- Each question is one no read can answer. For each, the read you tried.
- What you assumed is stated as a fact, so it shows as assumed.
- What is not described is said: the tables at table level only, the columns left out.

## What the answer tells you

After each `write`, before the next call:

- `load_changed`, `tables`: the tables whose rows changed, and each view above them read to the end.
- `filters_broken`, `checks`: a rule and the rows that break it. Look at them beside rows that hold.
- `facts_not_understood`: a property or value the vocabulary does not know. Nothing watches that fact.
- `failed_after_call`: a load the engine stopped; the table stands as before.

A red rule is the lake working. Never change a rule, a limit or the rows to make it green.

## A second agent, where your client can start one

Looking widely at a table produces a lot that leads nowhere. Give that look to an agent that has not seen your
reasoning. It speaks for the data; the interpretation is yours.

> Describe `<source>.<table>` through the lake's `read` tool only, as the data shows itself: what one row looks
> like, how each column is filled and distributed, how the columns move with each other and over time, and
> everything that is not uniform: a break, a gap, a group that behaves unlike the rest. Per item the query that
> shows it and how many rows it concerns. Do not say what it means, whether it is an error or whether it matters,
> and leave nothing out because it is probably fine. Return the list, nothing else.

Each item is then covered by a stated fact, or it becomes a fact, a rule, a check or a question.

## What you leave

```sql read
FROM gloss.contract('<source>'); FROM gloss.open_questions('<source>');
SELECT object_name, column_name, property, value, decided, measured FROM gloss.facts('<source>') WHERE part = '';
SELECT c.object_name, count(*) AS columns, count(f.column_name) AS described
FROM gloss.columns c
LEFT JOIN (SELECT DISTINCT object_name, column_name FROM gloss.facts('<source>') WHERE part = '' AND property = 'description') f
  ON f.object_name = c.object_name AND f.column_name = c.column_name
WHERE c.schema_name = '<source>' AND c.part = '' GROUP BY 1;
```

The last read is how far the source is described: per table its columns and how many of them say what they record.

Your report, from these reads: what the source is; how far it is described; what is measured and what the rules
find; what is your reading; what waits for its owner; what nobody can know yet and what watches it.
