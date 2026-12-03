---
name: explore
description: Look at sources and at what the lake already holds before anything is built - which files a source has, what a table contains, what is already stated, checked and asked. Use first in a lake you do not know, or before proposing what to build.
---

# Explore

Exploring changes nothing that others rely on. Its result is a
proposal: what could be built, from which sources, and what is unclear.

## What the lake already holds

Read before you load. Another session may have done the work.

```sql
SELECT name, location, description FROM gloss.source;
SELECT schema_name, table_name FROM gloss.catalog_tables WHERE schema_name NOT LIKE 'gloss%' AND schema_name <> 'main';
SELECT subject, key, value, reason, actor_kind, decision_id FROM gloss.statement ORDER BY stated_at;
SELECT * FROM gloss.check_state;
SELECT * FROM gloss.output;
SELECT * FROM gloss.question_open;
SELECT * FROM gloss.column_without_check;
```

## What a source holds

A file is read by a load, never by a query (`doc://glossdb/reference.md`,
"Loading a file").

1. Declare the source once (`gloss.source`) and create its schema
   with its parts: `<source>`, `<source>._build`, `<source>._checks`.
   A source's loads are views in `<source>._build`, and each fills a
   table directly in `<source>`.
2. Load the list of its files: a load over `glob('<location>/**')`.
3. Load the texts that describe the data (`read_text`), and read them
   before the data.
4. Load a file only to look at it when its name and description do not
   say enough. A load is kept and has a history; do not load what you
   will not need.

## Looking at a table

- `DESCRIBE <schema>.<table>`, then counts, not rows:
  `SELECT count(*), count(DISTINCT <column>), count(*) FILTER (WHERE <column> IS NULL)`.
- `gloss.measurement` already holds `row_count` and, per column,
  `null_values`, `distinct_values` and, for numbers, `sum`, `min` and
  `max`.
- Text columns that should be numbers or dates:
  `SELECT * FROM gloss.text_shape('<schema>.<table>')`.
- For a coded column: `SELECT <column>, count(*) … GROUP BY 1 ORDER BY 2 DESC`.
- Candidate keys: `SELECT * FROM gloss.key_candidate`.
- Whether a column refers to another table:
  `SELECT * FROM gloss.value_overlap('<schema>.<table>', <column>, '<schema>.<table>', <column>)`.

The skill `quality` says how a finding becomes a statement and a check.

## What you leave

Say what you found in your answer: the sources, what each could give,
and what only a person can settle: what neither the data nor a
document you hold decides, and what changes a result someone relies
on. Such a question goes into the lake (`gloss.question`), with the
columns it concerns and what the data shows. Whatever you make while looking
stays in the source's `_build`. Build nothing yet: building follows the
skill `build`.
