---
name: explore
description: Understand the sources and what the lake already holds, before anything is agreed or built - what each source is, how you read it, what is already stated, checked and asked, and what is unclear. Use first in a lake you do not know.
---

# Explore

Before a contract is agreed or an output built, someone has to understand the sources.
That is you. Exploring changes nothing that others rely on: it runs in `read` calls.

The craft for this job, with the statements, is `skill://practice/SKILL.md`, sections 1 to 4. Read it
before you look at data, join it, sum it or check it.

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

## Read each source as a model

Go through the tables the output needs in this order. Each answer is a stated fact
when the table is loaded (the property in brackets; the page, "The model").

1. **What one row is** (`grain`) and which columns identify it (`key`). Measure it:
   the rows and the distinct keys are equal (`gloss.key_candidate`, `gloss.key_repeats`).
2. **Fact or dimension** (`role` on the table). A fact records events or states and
   carries numbers. A dimension describes what facts refer to.
3. **Each column's role** (`role`): key, measure, dimension, time or attribute. The
   time column is when the row's event happened; a due date is an attribute.
4. **Each measure**: its `unit` and its `additivity`. Where one row holds numbers that
   depend on each other (a quantity, a price and an amount; a net, a tax and a
   gross), measure that they agree. It shows which column is which, and in what unit.
5. **Each key that points to another table**: measure the link both ways
   (`gloss.value_overlap`, `gloss.orphans`): how many values find a partner, and how
   many rows a value has on each side. One row per value on the far side is a lookup
   and keeps the rows as they are. More than one multiplies them, and every sum after
   that join is too large.
6. **Each dimension**: its values and how often each occurs, against the code list a
   document gives. Where a dimension table keeps a history (valid from, valid to), say
   which version a fact row refers to.
7. **Each measure by its dimensions and over time** (the page's read). Read down each
   member: a period without rows, a level that shifts from one period to the next, a
   column that goes empty, a member that starts or stops. Read across members: one
   that is far off the others. Each is a fact about the source (a unit, a migration,
   a season) or a fault in it. A document or the steward says which.
8. **Several sources of the same thing**: the same measure in the same unit and the
   same dimension in the same codes, or a stated conversion and mapping. Measure it:
   the typical value of a measure and the values of a dimension, source by source,
   side by side.

## Measure before you ask

A person decides meaning, definitions and what a broken rule costs. The data settles
the rest, so measure it and state what you measured.

| The question | Settle it with |
|---|---|
| what identifies a row | `gloss.key_candidate`, `gloss.key_repeats` |
| do two tables join, and does the join multiply rows | `gloss.value_overlap`, `gloss.orphans` |
| which unit, which of two similar columns is which | the numbers of one row against each other; the typical value against another source's |
| is a column a code, a number or a date | `gloss.text_shape`, its distinct values |
| did something change in the source over time | the measure by dimension and period |
| does a figure add up | the sum of the parts against the whole, in one query |

## What you leave

Your reading of each source and what it rests on, what the sources can give for the
output that was asked for, and what is unclear. What neither the data nor a document
settles, and a result someone relies on changes with, goes into the lake as a question
(`gloss.question`), with the columns it concerns and what the data shows. The rest of
your reading becomes stated facts when the source is loaded (the skill `build`).
