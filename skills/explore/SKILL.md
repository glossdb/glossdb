---
name: explore
description: Look at sources and at what the lake already holds before anything is built - which files a source has, what a table contains, what is already stated, checked and asked. Use first in a lake you do not know, and before you agree or build.
---

# Explore

Exploring changes nothing that others rely on. It runs in `read` calls.
Its result is a proposal: what could be built, from which sources, and
what is unclear.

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

## What a source holds

A `read` call may look at a file directly. Nothing is stored.

```sql read
DESCRIBE FROM read_csv('<file>');
SELECT column_name, column_type, null_percentage, approx_unique, min, max FROM (SUMMARIZE FROM read_csv('<file>'));
```

1. List the files first (`SELECT file FROM glob('<folder>/**')`), and
   read the texts that describe the data (`read_text`) before the data.
2. Look at a file only when its name and description do not say enough.
3. Counts before rows: `count(*)`, `count(DISTINCT <column>)`,
   `count(*) FILTER (WHERE <column> IS NULL)`. For a coded column:
   `SELECT <column>, count(*) … GROUP BY 1 ORDER BY 2 DESC`.
4. A candidate key is filled in every row and holds no value twice:
   `SELECT <key>, count(*) … GROUP BY ALL HAVING count(*) > 1` returns
   nothing. On a loaded table: `gloss.key_candidate`, `gloss.key_repeats`.
5. Whether a column refers to another table: count its values that the
   other table's key does not hold. On loaded tables:
   `gloss.value_overlap` and `gloss.orphans`. Two columns that share
   few values do not relate, whatever their names say.
6. What a text column holds, on a loaded table: `gloss.text_shape`.

A table that is already loaded is looked at the same way, by its name.
The skill `quality` says how a finding becomes a stated fact and a
check.

## What you leave

Say what you found in your answer: the sources, what each could give,
and what only a person can settle: what neither the data nor a document
you hold decides, and what changes a result someone relies on. Such a
question goes into the lake (`gloss.question`), with the columns it
concerns and what the data shows. Build nothing yet: building follows
the skill `build`.
