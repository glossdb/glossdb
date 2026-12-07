---
name: explore
description: Understand the sources and what the lake already holds, before anything is agreed or built - what each source is, how you read it, what is already stated, checked and asked, and what is unclear. Use first in a lake you do not know.
---

# Explore

Before a contract is agreed or an output built, someone has to understand the sources.
That is you. Exploring changes nothing that others rely on: it runs in `read` calls.

## Who you work with

- **The steward of each source** knows what it records and how it is delivered. They
  may not be there. Then the documents that came with the source stand in, and you say
  what a steward would have to confirm.
- **Whoever asked for the work**, so that you look at what their output needs.

## What is yours

How you read the sources: what one row of a table is, how the tables relate, which of
them hold measures and which describe them, how the source delivers, which way of
modelling fits. Use the practice of data engineering you
know and call things by their usual names. Then say how you read each source and what
you read it from. That reading is the ground the contract, the build and every later
delivery stand on, and a person must be able to disagree with it.

## What the lake already holds

Read before you load. Another session may have done the work.

```sql read
SELECT schema_name, comment FROM gloss.schema_comment;
SELECT schema_name, part, object_name, kind FROM gloss.object WHERE live AND schema_name <> 'gloss';
SELECT schema_name, part, object_name, column_name, property, value, author, reason FROM gloss.fact_now;
FROM gloss.check_state;
FROM gloss.question_open;
FROM gloss.build_state;
```

`gloss.check_state` gives each check with the query that returns its
state (`sql`): run it to see the rows the check finds now.

What others stated and decided before you is where you start. Read which of your kind
of assumption a person corrected (`gloss.decision`, `answer`): it says what to ask
sooner in this lake.

## What a source holds

A `read` call may look at a file directly. Nothing is stored.

```sql read
DESCRIBE FROM read_csv('<file>');
SELECT column_name, column_type, null_percentage, approx_unique, min, max FROM (SUMMARIZE FROM read_csv('<file>'));
```

List the files first (`SELECT file FROM glob('<folder>/**')`) and read the texts that
describe the data (`read_text`) before the data. How you measure is yours. The lake
has reads for a loaded table that save you writing them: `gloss.key_candidate`,
`gloss.key_repeats`, `gloss.value_overlap`, `gloss.orphans`, `gloss.text_shape` (the
page lists them).

## What you leave

Your reading of each source and what it rests on, what the sources can give for the
output that was asked for, and what is unclear. What neither the data nor a document
settles, and a result someone relies on changes with, goes into the lake as a question
(`gloss.question`), with the columns it concerns and what the data shows. The rest of
your reading becomes stated facts when the source is loaded (the skill `build`).
