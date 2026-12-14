-- Reads over DuckLake's own record, the server's model and our metadata. Nothing here is stored. Each takes the
-- source or contract it is about, and reads only the layers before it in this file.

-- 1. Facts.
-- Every stated fact of a source or contract as it stands: on the schema itself (`<schema>._gloss.schema_comment`,
-- the newest row), on its tables and views and on their columns, one row per key, with who and why. A comment that
-- is not a JSON object is a description in plain words. A fact belongs to a name: a replaced view keeps what was
-- stated on the one before it. A fact on a column that is no longer there has ended; on a view the engine no longer
-- accepts no column is known, so its facts stand.
-- What a fact rests on is two things that do not exclude each other. `decided`: a person stated it, or its comment
-- names a decision (`decision`) that a person gave on a question about this very table, view or column: the
-- question lists it among its `subjects` and put a form or a plain question, not a table to look at. A decision on
-- a `proposal` settles which columns an output has and what they are called, and nothing that is stated on them.
-- `measured`: the lake watches it at every change: a stated filter or a key, whose breaking rows the row view
-- marks (stated on the table or view, or on the build view that fills the table), or a check, whose rows are what it finds. Neither: an agent stated it and nothing watches it. `leave_out` names rules stated on the same table or column. `problem`: the vocabulary does not know the property (a misspelt name, or one
-- to declare with a row in gloss.vocabulary), or the value is not of a JSON type the vocabulary gives it.
CREATE MACRO gloss.facts(of) AS TABLE
WITH n AS (SELECT object_id, any_value(part) AS part, arg_max(object_name, begin_snapshot) AS object_name FROM gloss._lib.named WHERE schema_name = of GROUP BY 1),
c AS (
  SELECT n.part, n.object_name, '' AS column_name, t.begin_snapshot AS snapshot_id, t.value AS comment
  FROM __ducklake_metadata_lake.ducklake_tag t JOIN n USING (object_id) WHERE t.key = 'comment'
  UNION ALL
  SELECT n.part, n.object_name, k.column_name, t.begin_snapshot, t.value
  FROM __ducklake_metadata_lake.ducklake_column_tag t JOIN n ON n.object_id = t.table_id
  JOIN (SELECT table_id, column_id, arg_max(column_name, begin_snapshot) AS column_name
        FROM __ducklake_metadata_lake.ducklake_column GROUP BY 1, 2) k USING (table_id, column_id) WHERE t.key = 'comment'
  UNION ALL
  SELECT n.part, n.object_name, t.column_name, t.begin_snapshot, t.value
  FROM __ducklake_metadata_lake.ducklake_view_column_tag t JOIN n ON n.object_id = t.view_id WHERE t.key = 'comment'),
has AS (SELECT part, object_name, column_name FROM gloss.columns WHERE schema_name = of),
said AS (
  SELECT c.part, c.object_name, c.column_name, c.snapshot_id, c.comment
  FROM (FROM c QUALIFY row_number() OVER (PARTITION BY part, object_name, column_name ORDER BY snapshot_id DESC) = 1) c
  WHERE EXISTS (FROM gloss.objects o WHERE (o.schema_name, o.part, o.object_name) = (of, c.part, c.object_name))
    AND (c.column_name = '' OR (c.part, c.object_name, c.column_name) IN (FROM has) OR (c.part, c.object_name) NOT IN (SELECT part, object_name FROM has))
  UNION ALL
  SELECT '', '', '', snapshot_id, comment::VARCHAR FROM (FROM gloss._lib.rows(of, 'schema_comment') ORDER BY snapshot_id DESC, rowid DESC LIMIT 1)),
f AS (
  SELECT of AS schema_name, s.part, s.object_name, s.column_name, k.key AS property, k.value, s.snapshot_id, w.author, w.commit_message AS reason
  FROM said s JOIN __ducklake_metadata_lake.ducklake_snapshot_changes w USING (snapshot_id),
       json_each(CASE WHEN s.comment IS NULL THEN '{}' WHEN coalesce(TRY(json_type(s.comment)), '') = 'OBJECT' THEN s.comment ELSE json_object('description', s.comment) END) k),
-- the questions a person decided that asked about a term, not about a table to look at
given AS (
  SELECT q.question_id, any_value(q.subjects) AS subjects
  FROM query_table(gloss._lib.ident(of) || '._gloss.question') q JOIN query_table(gloss._lib.ident(of) || '._gloss.decision') a USING (question_id)
  WHERE q.proposal IS NULL AND a.answer <> 'unknown' GROUP BY 1)
SELECT f.*, d.value->>'$' AS decision,
       f.author LIKE 'person:%' OR g.question_id IS NOT NULL AS decided,
       (f.column_name <> '' AND (f.property = 'references' OR 'breaks_' || f.property IN (
         SELECT function_name FROM duckdb_functions() WHERE database_name = 'lake' AND schema_name = '_lib')))
         OR (f.column_name = '' AND f.object_name <> '' AND (f.property = 'check'
           OR (f.property = 'key' AND f.part IN ('', '_build') AND json_type(f.value) = 'ARRAY'))) AS measured,
       CASE WHEN p.name IS NULL THEN 'not in gloss.vocabulary'
            WHEN NOT list_contains(string_split(p.shape, '|'), json_type(f.value)) THEN 'is ' || json_type(f.value) || ', stated as ' || p.shape
            WHEN f.property = 'leave_out' AND len(list_filter(TRY_CAST(f.value AS VARCHAR[]), lambda x: NOT list_contains(b.stated, x))) > 0
            THEN 'names a rule that is not stated here' END AS problem
FROM f
LEFT JOIN f d ON d.property = 'decision' AND (d.part, d.object_name, d.column_name) = (f.part, f.object_name, f.column_name)
LEFT JOIN given g ON g.question_id = d.value->>'$'
                 AND list_contains(g.subjects, list_filter([of, f.part, f.object_name, f.column_name], lambda x: x <> ''))
-- the rules stated on a name; a table's key is also the one stated on the view that fills it
LEFT JOIN (SELECT part, object_name, column_name, list(property) AS stated
           FROM (SELECT part, object_name, column_name, property FROM f
                 UNION SELECT '', t.value->>-1, '', 'key' FROM f t JOIN f k USING (part, object_name, column_name)
                 WHERE t.column_name = '' AND t.property = 'table' AND k.property = 'key' AND json_type(t.value) = 'ARRAY'
                   AND t.value->>0 = of AND (json_array_length(t.value) = 2 OR t.value->>1 = '')) GROUP BY ALL) b
       ON f.property = 'leave_out' AND (b.part, b.object_name, b.column_name) = (f.part, f.object_name, f.column_name)
LEFT JOIN (SELECT name, arg_max(shape, snapshot_id) AS shape FROM gloss.vocabulary GROUP BY 1) p ON p.name = f.property;

-- A rule a stated fact brings: the rows of a column that break it. One macro per property that has one.
-- `stated` is the comment's value; where it names another column of the row ({"column": ...}), `r` holds that column.
CREATE MACRO gloss._lib.bound(stated, r) AS CASE WHEN json_type(stated) = 'OBJECT' THEN to_json(r)->>(stated->>'column') ELSE stated->>'$' END;
-- Two values are compared as numbers where both are numbers (1 and 1.00 are the same, 2.5 is not 3), as given otherwise.
CREATE MACRO gloss._lib.number(x) AS TRY_CAST(x::VARCHAR AS DOUBLE);
CREATE MACRO gloss._lib.same(a, b) AS coalesce(gloss._lib.number(a) = gloss._lib.number(b), a::VARCHAR = b::VARCHAR);
CREATE MACRO gloss._lib.breaks_required(v, stated, r := NULL) AS v IS NULL AND CASE WHEN json_type(stated) = 'OBJECT'
  THEN gloss._lib.same(to_json(r)->>(stated->'when'->>'column'), stated->'when'->>'is') ELSE stated::BOOLEAN END;
CREATE MACRO gloss._lib.breaks_allowed_values(v, stated, r := NULL) AS v IS NOT NULL
  AND NOT list_bool_or(list_transform(stated::VARCHAR[], lambda x: gloss._lib.same(x, v)));
CREATE MACRO gloss._lib.breaks_minimum(v, stated, r := NULL) AS
  coalesce(gloss._lib.number(v) < gloss._lib.number(gloss._lib.bound(stated, r)), v < cast_to_type(gloss._lib.bound(stated, r), v));
CREATE MACRO gloss._lib.breaks_maximum(v, stated, r := NULL) AS
  coalesce(gloss._lib.number(v) > gloss._lib.number(gloss._lib.bound(stated, r)), v > cast_to_type(gloss._lib.bound(stated, r), v));
CREATE MACRO gloss._lib.breaks_pattern(v, stated, r := NULL) AS NOT regexp_matches(v::VARCHAR, stated->>'$');
-- A relationship reads another table, so the row view holds it as a query of its own and no macro: the table a
-- stated `references` names, by its parts.
CREATE MACRO gloss._lib.referenced(stated) AS {
  'schema_name': string_split(stated->>'table', '.')[1],
  'part': CASE WHEN len(string_split(stated->>'table', '.')) > 2 THEN string_split(stated->>'table', '.')[2] ELSE '' END,
  'object_name': string_split(stated->>'table', '.')[-1]};


-- 2. The graph, column by column. (Who reads whom: gloss.upstream and gloss.downstream.)
-- Lineage, one step: for the views given by their ids, each output column
-- with the columns its value comes from (`basis` 'value', `made_by`: direct, expression, aggregation, …) and, with
-- no column name, the columns that decide which rows the view has (`basis` 'rows', `made_by`: join, filter, group, …).
-- `gone`: columns tables no longer have, to read a view as if they were still there (gloss.broken_views).
-- The server's function `gloss_lineage` reads the view's text as DuckLake keeps it, given the columns of what the
-- view names. The server keeps the result per view in its model (gloss._lib.column_edge) and reads it again when
-- the view or something below it is defined anew; the reads follow the model. A value or a row condition made from constants written into the view names the view
-- itself with no column: the column ends there. Where polyglot follows a column to a name inside the query and not
-- to a table, the row has `basis` 'not read' and in `made_by` the place: `<join, filter, …> on <the name>`.
-- A view that reads no table or view of the lake (a build view over a file) is where its columns end: each names
-- the view itself with no column.
CREATE MACRO gloss._lib.step(ids, gone := CAST([] AS STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, column_name VARCHAR, column_type VARCHAR)[])) AS TABLE
WITH v AS (SELECT o.object_id, o.schema_name, o.part, o.object_name, w.sql
           FROM gloss.objects o JOIN __ducklake_metadata_lake.ducklake_view w ON w.view_id = o.object_id AND w.end_snapshot IS NULL
           WHERE list_contains(ids, o.object_id)),
k AS (SELECT schema_name, part, object_name, list({'name': column_name, 'type': column_type} ORDER BY column_order) AS columns
      FROM (SELECT schema_name, part, object_name, column_name, column_type, column_order FROM gloss.columns
            UNION ALL SELECT g.schema_name, g.part, g.object_name, g.column_name, g.column_type, NULL FROM (SELECT unnest(gone) AS g))
      GROUP BY ALL),
t AS (SELECT e.view_id AS object_id,
             to_json(list(json_object('schema_name', k.schema_name, 'part', k.part, 'object_name', k.object_name, 'columns', k.columns)))::VARCHAR AS tables
      FROM gloss._lib.edge e JOIN k ON (k.schema_name, k.part, k.object_name) = (e.in_schema, e.in_part, e.in_object)
      WHERE list_contains(ids, e.view_id) GROUP BY ALL),
a AS MATERIALIZED (SELECT v.object_id, v.schema_name, v.part, v.object_name, gloss_lineage(v.sql, coalesce(t.tables, '[]'))::JSON AS a,
                          t.tables IS NOT NULL AS reads_tables
                   FROM v LEFT JOIN t USING (object_id)),
e AS (
SELECT object_id, schema_name, part, object_name, c->>'name' AS column_name, 'value' AS basis, c->>'made_by' AS made_by,
       f->>'schema_name' AS in_schema, f->>'part' AS in_part, f->>'object_name' AS in_object, f->>'column_name' AS in_column
FROM a, unnest(from_json(a->'columns', '["JSON"]')) AS x(c), unnest(from_json(c->'from', '["JSON"]')) AS y(f)
WHERE f->>'schema_name' IS NOT NULL
UNION ALL
SELECT object_id, schema_name, part, object_name, '', 'rows', r->>'used_in', r->>'schema_name', r->>'part', r->>'object_name', r->>'column_name'
FROM a, unnest(from_json(a->'rows', '["JSON"]')) AS x(r) WHERE r->>'schema_name' IS NOT NULL
UNION ALL
SELECT object_id, schema_name, part, object_name, '', 'not read', a->>'error', NULL, NULL, NULL, NULL FROM a WHERE a->>'error' IS NOT NULL
UNION ALL
-- a column the engine gives a view of lake tables and the reading of its query does not list (PIVOT, COLUMNS(), a
-- struct's star): its sources are not known, and it says so
SELECT a.object_id, a.schema_name, a.part, a.object_name, c.column_name, 'not read', 'value of a column the reading of the query does not list', NULL, NULL, NULL, NULL
FROM a JOIN gloss_model.column c ON c.view_id = a.object_id
WHERE a.reads_tables AND a.a->>'error' IS NULL
  AND NOT list_contains(list_transform(from_json(a.a->'columns', '["JSON"]'), lambda x: lower(x->>'name')), lower(c.column_name))
UNION ALL
SELECT DISTINCT object_id, schema_name, part, object_name, c->>'name', 'value', c->>'made_by', schema_name, part, object_name, NULL
FROM a, unnest(from_json(a->'columns', '["JSON"]')) AS x(c), unnest(from_json(c->'from', '["JSON"]')) AS y(f) WHERE f->>'constants' IS NOT NULL
UNION ALL
SELECT DISTINCT object_id, schema_name, part, object_name, '', 'rows', r->>'used_in', schema_name, part, object_name, NULL
FROM a, unnest(from_json(a->'rows', '["JSON"]')) AS x(r) WHERE r->>'constants' IS NOT NULL
UNION ALL
SELECT DISTINCT object_id, schema_name, part, object_name, c->>'name', 'not read', 'value from ' || coalesce(nullif(f->>'inside', ''), f->>'column_name'), NULL, NULL, NULL, NULL
FROM a, unnest(from_json(a->'columns', '["JSON"]')) AS x(c), unnest(from_json(c->'from', '["JSON"]')) AS y(f) WHERE f->>'inside' IS NOT NULL AND reads_tables
UNION ALL
-- a view that reads nothing of the lake (a file, a function, values): each column the engine gives it ends there
SELECT a.object_id, a.schema_name, a.part, a.object_name, c.column_name, 'value', 'outside the lake', a.schema_name, a.part, a.object_name, NULL
FROM a JOIN gloss_model.column c ON c.view_id = a.object_id WHERE NOT a.reads_tables AND a.a->>'error' IS NULL
UNION ALL
SELECT DISTINCT object_id, schema_name, part, object_name, '', 'not read', (r->>'used_in') || ' on ' || coalesce(nullif(r->>'inside', ''), r->>'column_name'), NULL, NULL, NULL, NULL
FROM a, unnest(from_json(a->'rows', '["JSON"]')) AS x(r) WHERE r->>'inside' IS NOT NULL AND reads_tables)
-- a column is named as the engine names it in the view, whatever case the query wrote it in
SELECT e.object_id, e.schema_name, e.part, e.object_name, coalesce(c.column_name, e.column_name) AS column_name,
       e.basis, e.made_by, e.in_schema, e.in_part, e.in_object, e.in_column
FROM e LEFT JOIN gloss_model.column c ON c.view_id = e.object_id AND lower(c.column_name) = lower(e.column_name);

-- The model's column edges by the view's place: one step, as gloss._lib.step gave it when the view was last read.
CREATE VIEW gloss._lib.column_edge AS
SELECT o.object_id, o.schema_name, o.part, o.object_name, e.column_name, e.basis, e.made_by, e.in_schema, e.in_part, e.in_object, e.in_column
FROM gloss_model.column_edge e JOIN gloss.objects o ON o.object_id = e.view_id;

-- Where a view's columns come from: for each output column the columns of tables its value is made from, through
-- every view between and across schemas (`basis` 'value'); and, with no column name, the columns of tables that
-- decide which rows it has, its own joins, filters and groups and those of the views it reads (`basis` 'rows').
-- `distance`: the views on the shortest way, 1 for what the view names itself. A column ends at a table, or at a view
-- that makes it from constants or reads it from a file (`in_column` NULL). `basis` 'not read': a view on the way (`in_schema`, `in_part`,
-- `in_object`) with a place that is not followed to a table, the place in `in_column`.
-- For a view in a part: gloss.column_lineage('<schema>', '<view>', of_part := '_checks').
CREATE MACRO gloss.column_lineage(of, of_view, of_part := '') AS TABLE
WITH RECURSIVE h AS MATERIALIZED (FROM gloss._lib.column_edge WHERE object_id IN (
  SELECT object_id FROM gloss.upstream(of, of_view, of_part := of_part) WHERE kind = 'view'
  UNION ALL SELECT object_id FROM gloss.objects WHERE (schema_name, part, object_name) = (of, of_part, of_view))),
w AS (
  SELECT column_name, basis, in_schema, in_part, in_object, in_column, 1 AS distance FROM h
  WHERE (schema_name, part, object_name) = (of, of_part, of_view) AND basis <> 'not read'
  UNION
  -- through a view: its column's value sources carry on; what decides its rows decides the rows above
  SELECT CASE WHEN h.basis = 'rows' THEN '' ELSE w.column_name END, CASE WHEN h.basis = 'rows' THEN 'rows' ELSE w.basis END,
         h.in_schema, h.in_part, h.in_object, h.in_column, w.distance + 1
  FROM w JOIN h ON (h.schema_name, h.part, h.object_name) = (w.in_schema, w.in_part, w.in_object)
               AND (h.basis = 'rows' OR (h.basis = 'value' AND h.column_name = w.in_column))
  WHERE w.distance < 100 AND w.in_column IS NOT NULL)
SELECT w.column_name, w.basis, w.in_schema, w.in_part, w.in_object, w.in_column, min(w.distance) AS distance
FROM w JOIN gloss.objects o ON (o.kind = 'table' OR w.in_column IS NULL) AND (o.schema_name, o.part, o.object_name) = (w.in_schema, w.in_part, w.in_object)
GROUP BY ALL
UNION ALL
SELECT DISTINCT column_name, 'not read', schema_name, part, object_name, made_by, NULL FROM h WHERE basis = 'not read'
UNION ALL SELECT NULL, NULL, NULL, NULL, NULL, NULL, NULL WHERE NOT gloss._lib.there(of, of_part, of_view);

-- What rests on a column of a table: the columns of views whose value is made from it, through every view between
-- and across schemas (`basis` 'value'); and, with no column name, the views whose rows it decides (`basis` 'rows').
-- A column of a view is asked the same way, by the view and its column. `basis` 'not read', once per view: a view
-- above with a place that is not followed to a table; whether it depends is in its query.
CREATE MACRO gloss.column_impact(of, of_table, of_column, of_part := '') AS TABLE
WITH RECURSIVE h AS MATERIALIZED (FROM gloss._lib.column_edge WHERE object_id IN (
  SELECT object_id FROM gloss.downstream(of, of_table, of_part := of_part))),
w AS (
  SELECT h.schema_name, h.part, h.object_name, h.column_name AS dependent_column, h.basis, 1 AS distance FROM h
  WHERE (h.in_schema, h.in_part, h.in_object, h.in_column) = (of, of_part, of_table, of_column)
  UNION
  -- a view reading a dependent column depends by value or by rows; a view reading a view whose rows depend, by rows
  SELECT h.schema_name, h.part, h.object_name, CASE WHEN w.basis = 'rows' OR h.basis = 'rows' THEN '' ELSE h.column_name END,
         CASE WHEN w.basis = 'rows' OR h.basis = 'rows' THEN 'rows' ELSE 'value' END, w.distance + 1
  FROM w JOIN h ON (h.in_schema, h.in_part, h.in_object) = (w.schema_name, w.part, w.object_name)
               AND (w.basis = 'rows' OR h.in_column = w.dependent_column) AND h.basis <> 'not read' AND h.in_column IS NOT NULL
  WHERE w.distance < 100)
SELECT schema_name, part, object_name, dependent_column AS column_name, basis, min(distance) AS distance FROM w GROUP BY ALL
UNION ALL
SELECT DISTINCT schema_name, part, object_name, '', 'not read', NULL FROM h WHERE basis = 'not read'
UNION ALL SELECT NULL, NULL, NULL, NULL, NULL, NULL WHERE NOT gloss._lib.there(of, of_part, of_table, of_column := of_column);

-- The stated key of each table and output of a source or contract: the columns that say which thing a row is
-- about. An output states it on itself; a table has the key of the view that fills it.
CREATE MACRO gloss._lib.keys(of) AS TABLE
WITH f AS (FROM gloss.facts(of) WHERE column_name = '' AND object_name <> '' AND json_type(value) = 'ARRAY')
SELECT object_name, TRY_CAST(value AS VARCHAR[]) AS key FROM f WHERE part = '' AND property = 'key'
UNION
SELECT t.value->>-1, TRY_CAST(k.value AS VARCHAR[]) FROM f t JOIN f k USING (part, object_name)
WHERE t.property = 'table' AND k.property = 'key' AND t.value->>0 = of AND (json_array_length(t.value) = 2 OR t.value->>1 = '');

-- 3. State.
-- Each check of a source or contract with its rule, and the statement that gives its state when it is run.
-- Add AT (VERSION => n) after the name for its state at an earlier snapshot.
CREATE MACRO gloss.checks(of) AS TABLE
SELECT f.schema_name, f.part, f.object_name, f.value->>'rule' AS rule, f.value->>'severity' AS severity, f.value->>'dimension' AS dimension,
       'SELECT count(*) AS rows_found FROM ' || gloss._lib.sql_name(f.schema_name, f.part, f.object_name) AS sql
FROM gloss.facts(of) f WHERE f.property = 'check' AND f.column_name = '' AND f.object_name <> '';

-- What of the model of a source or an output nobody stated yet. For each table and each view: what one row is,
-- what identifies it, whether it is a fact or a dimension, the kind of a fact. For the columns people read, those
-- of an output's views and those of a source's tables that a view names (the server's row views aside): a number without a role (nobody said
-- whether it may be summed), and a measure's unit and how it adds up; for a table's column also what it records.
-- A column of a table no view names is not listed: it is described when something reads it. A text or a date
-- needs no role to be read rightly, so none is asked for. Nothing is wrong where a row stands here: it is what
-- someone who builds on it or reads it cannot know yet.
CREATE MACRO gloss.unspecified(of) AS TABLE
WITH o AS (SELECT o.object_name, o.kind FROM gloss.objects o WHERE o.schema_name = of AND o.part = ''),
f AS (SELECT object_name, column_name, property, value->>'$' AS said FROM gloss.facts(of) WHERE part = ''),
named AS (SELECT DISTINCT in_object, in_column FROM gloss._lib.column_edge
          WHERE in_schema = of AND in_part = '' AND part <> '_rows' AND basis <> 'not read' AND in_column <> ''),
c AS (SELECT n.object_name, n.column_name, n.kind,
             regexp_matches(n.column_type, '^(u?(tiny|small|big|huge)?int|integer|double|float|decimal|real|numeric)') AS number,
             (SELECT any_value(said) FROM f WHERE (f.object_name, f.column_name, f.property) = (n.object_name, n.column_name, 'role')) AS role
      FROM gloss.columns n WHERE n.schema_name = of AND n.part = ''
        AND (n.kind = 'view' OR (n.object_name, n.column_name) IN (FROM named)))
SELECT of AS schema_name, o.object_name, '' AS column_name, p.property FROM o, (SELECT unnest(['grain', 'role']) AS property) p
WHERE NOT EXISTS (FROM f WHERE (f.object_name, f.column_name, f.property) = (o.object_name, '', p.property))
UNION ALL
SELECT of, o.object_name, '', 'key' FROM o WHERE o.object_name NOT IN (SELECT object_name FROM gloss._lib.keys(of))
UNION ALL
SELECT of, o.object_name, '', 'fact_type' FROM o
WHERE EXISTS (FROM f WHERE (f.object_name, f.column_name, f.property, f.said) = (o.object_name, '', 'role', 'fact'))
  AND NOT EXISTS (FROM f WHERE (f.object_name, f.column_name, f.property) = (o.object_name, '', 'fact_type'))
UNION ALL
SELECT of, c.object_name, c.column_name, 'description' FROM c
WHERE c.kind = 'table' AND NOT EXISTS (FROM f WHERE (f.object_name, f.column_name, f.property) = (c.object_name, c.column_name, 'description'))
UNION ALL
SELECT of, object_name, column_name, 'role' FROM c WHERE role IS NULL AND number
UNION ALL
SELECT of, c.object_name, c.column_name, p.property FROM c, (SELECT unnest(['unit', 'additivity']) AS property) p
WHERE c.role = 'measure'
  AND NOT EXISTS (FROM f WHERE (f.object_name, f.column_name, f.property) = (c.object_name, c.column_name, p.property));

-- The questions of a source or contract nobody has decided yet: every column of its row, with who asked and when,
-- and what was said on it since without deciding it.
CREATE MACRO gloss.open_questions(of) AS TABLE
SELECT q.schema_name, q.question_id, q.subjects, q.question, q.evidence, q.form, q.proposal, n.author AS asked_by, q.snapshot_id,
       (SELECT list({'by': m.author, 'remark': r.remark} ORDER BY r.snapshot_id, r.rowid)
        FROM gloss._lib.rows(of, 'remark') r JOIN __ducklake_metadata_lake.ducklake_snapshot_changes m ON m.snapshot_id = r.snapshot_id
        WHERE r.question_id = q.question_id) AS remarks
FROM gloss._lib.rows(of, 'question') q JOIN __ducklake_metadata_lake.ducklake_snapshot_changes n ON n.snapshot_id = q.snapshot_id
WHERE NOT EXISTS (FROM gloss._lib.rows(of, 'decision') d WHERE d.question_id = q.question_id)
ORDER BY q.snapshot_id, q.rowid;

-- The newest outcome of each thing the server did for a source or contract that the lake does not show by itself:
-- a load, a row view. A row view the engine refused has no later outcome of its own: its failure ends when the view
-- was written after it, or when what it watches is gone. The lake shows both.
CREATE MACRO gloss.results(of) AS TABLE
SELECT r.* FROM (
  SELECT schema_name, kind, part, object_name, column_name, measure,
         arg_max_null(value, built_snapshot_id) AS value, arg_max_null(error, built_snapshot_id) AS error, max(built_snapshot_id) AS built_snapshot_id
  FROM gloss._lib.rows(of, 'result') GROUP BY ALL) r
WHERE NOT (r.kind = 'filters' AND (
  EXISTS (FROM gloss.objects v WHERE v.snapshot_id > r.built_snapshot_id AND (v.schema_name, v.part, v.object_name) = (r.schema_name, r.part, r.object_name))
  OR NOT EXISTS (FROM gloss.objects w WHERE (w.schema_name, w.part, w.object_name) = (r.schema_name, '', r.object_name))));

-- The lines of its files a source's newest load left out, per build view: what the engine's reader rejected, with
-- the line as it stood in the file. Only of a build view that reads with `store_rejects = true`; without it a
-- line that does not fit stops the load. A load the engine stopped later left no line out: nothing was loaded.
CREATE MACRO gloss.rejected(of) AS TABLE
SELECT j.schema_name, j.part, j.object_name, j.file, j.line, j.column_name, j.error_type, j.csv_line, j.error_message, j.built_snapshot_id
FROM gloss._lib.rows(of, 'rejected') j
JOIN gloss.results(of) r ON r.kind = 'build' AND (r.part, r.object_name, r.built_snapshot_id) = (j.part, j.object_name, j.built_snapshot_id)
ORDER BY j.part, j.object_name, j.file, j.line, j.column_name;

-- The views of a source or contract that read a column a table no longer has (dropped, or renamed), and that were
-- not changed since. From DuckLake's record of columns, the graph and the server's reading of the view: each view
-- over such a table is read with the table's columns as they were, so the column is matched by its table and not
-- by its name alone. No data is read. Only views that name the table; the views above them the engine refuses.
CREATE MACRO gloss.broken_views(of) AS TABLE
WITH reads AS MATERIALIZED (
  SELECT o.object_id, o.part, o.object_name, o.snapshot_id, t.schema_name AS in_schema, t.part AS in_part, t.object_name AS in_object, t.object_id AS table_id
  FROM gloss.objects o JOIN gloss._lib.edge e ON e.view_id = o.object_id
  JOIN gloss.objects t ON t.kind = 'table' AND (t.schema_name, t.part, t.object_name) = (e.in_schema, e.in_part, e.in_object)
  WHERE o.schema_name = of),
gone AS MATERIALIZED (
  SELECT DISTINCT r.table_id, r.in_schema AS schema_name, r.in_part AS part, r.in_object AS object_name, c.column_name, c.column_type, c.end_snapshot AS snapshot_id,
         (SELECT n.column_name FROM __ducklake_metadata_lake.ducklake_column n
          WHERE n.table_id = c.table_id AND n.column_id = c.column_id AND n.begin_snapshot = c.end_snapshot) AS renamed_to
  FROM __ducklake_metadata_lake.ducklake_column c JOIN reads r USING (table_id)
  WHERE c.end_snapshot IS NOT NULL AND c.parent_column IS NULL
    AND NOT EXISTS (FROM __ducklake_metadata_lake.ducklake_column l WHERE l.table_id = c.table_id AND l.end_snapshot IS NULL AND l.column_name = c.column_name)),
-- only the views over a table that lost a column are read
v AS MATERIALIZED (SELECT DISTINCT r.object_id, r.part, r.object_name, r.snapshot_id FROM reads r WHERE r.table_id IN (SELECT table_id FROM gone))
SELECT DISTINCT h.schema_name, h.part, h.object_name, g.schema_name AS in_schema, g.part AS in_part, g.object_name AS in_object,
       g.column_name, g.renamed_to, g.snapshot_id, n.author, n.commit_message AS reason
FROM gone g
JOIN gloss._lib.step((SELECT coalesce(list(object_id), []) FROM v),
       gone := (SELECT coalesce(list({'schema_name': schema_name, 'part': part, 'object_name': object_name, 'column_name': column_name, 'column_type': column_type}), []) FROM gone)) h
  ON (h.in_schema, h.in_part, h.in_object, h.in_column) = (g.schema_name, g.part, g.object_name, g.column_name)
JOIN v ON (v.part, v.object_name) = (h.part, h.object_name)
JOIN __ducklake_metadata_lake.ducklake_snapshot_changes n ON n.snapshot_id = g.snapshot_id
WHERE v.snapshot_id < g.snapshot_id;

-- 4. The contract.
-- Whether its owner accepted a contract: `active` where a person stated `status` `active` on the schema and it still
-- stands there, else `draft`, with who and in which snapshot. What is accepted is the contract's terms. A delivery
-- changes rows, never the status: how the data holds against the terms is what the checks and filters say.
CREATE MACRO gloss._lib.accepted(of) AS TABLE
SELECT CASE WHEN a.stands THEN 'active' ELSE 'draft' END AS status,
       CASE WHEN a.stands THEN a.said.snapshot_id END AS accepted_snapshot,
       CASE WHEN a.stands THEN (SELECT author FROM __ducklake_metadata_lake.ducklake_snapshot_changes n WHERE n.snapshot_id = a.said.snapshot_id) END AS accepted_by
-- `said`: the last time a person said active. It stands while no row after it says anything else.
FROM (SELECT said, said IS NOT NULL AND (other IS NULL OR other < said) AS stands
      FROM (SELECT max({'snapshot_id': r.snapshot_id, 'rowid': r.rowid}) FILTER (n.author LIKE 'person:%' AND r.comment->>'status' = 'active') AS said,
                   max({'snapshot_id': r.snapshot_id, 'rowid': r.rowid}) FILTER (r.comment->>'status' IS DISTINCT FROM 'active') AS other
            FROM gloss._lib.rows(of, 'schema_comment') r JOIN __ducklake_metadata_lake.ducklake_snapshot_changes n USING (snapshot_id))) a;

-- A contract as it stands, its facts side by side. Nothing is rolled into one figure: that is the owner's to say.
-- `changed_since`: the tables, views and columns of it on which something was stated, and the views that were
-- written, after its owner accepted it. The status stays; the owner sees what is new.
CREATE MACRO gloss.contract(of) AS TABLE
WITH f AS MATERIALIZED (FROM gloss.facts(of) WHERE property NOT IN ('decision', 'reason', 'status') AND (part = '' OR property = 'check')),
a AS MATERIALIZED (FROM gloss._lib.accepted(of)),
terms AS (
  SELECT count(*) FILTER (part = '' AND decided) AS terms_decided, count(*) FILTER (part = '' AND measured) AS terms_measured,
         count(*) FILTER (part = '' AND NOT decided AND NOT measured) AS terms_assumed,
         count(*) FILTER (property = 'check' AND column_name = '' AND object_name <> '') AS checks
  FROM f)
SELECT of AS schema_name, a.status, a.accepted_by, a.accepted_snapshot,
       (SELECT count(DISTINCT (object_name, column_name)) FROM f WHERE part = '' AND object_name <> '' AND snapshot_id > a.accepted_snapshot)
         + (SELECT count(*) FROM gloss.objects o WHERE o.schema_name = of AND o.part = '' AND o.snapshot_id > a.accepted_snapshot) AS changed_since,
       terms.*, (SELECT count(*) FROM gloss.open_questions(of)) AS questions_open
FROM terms, a;

-- A contract as a document of the Open Data Contract Standard 3.2. Its status is its owner's act (gloss._lib.accepted).
CREATE MACRO gloss.odcs(of) AS TABLE
WITH said AS (
  SELECT schema_name, object_name, column_name, json_group_object(property, value) AS s
  FROM gloss.facts(of) WHERE part = '' AND property NOT IN ('decision', 'reason', 'status') GROUP BY ALL),
typed AS (
  SELECT *, CASE WHEN column_type LIKE '%[]' THEN 'array' WHEN column_type LIKE 'struct%' THEN 'object' WHEN column_type LIKE 'map%' THEN 'map'
                 WHEN column_type LIKE 'bool%' THEN 'boolean' WHEN column_type LIKE 'timestamp%' THEN 'timestamp'
                 WHEN column_type LIKE 'date%' THEN 'date' WHEN column_type LIKE 'time%' THEN 'time'
                 WHEN regexp_matches(column_type, '^(u?(tiny|small|big|huge)?int|integer)') THEN 'integer'
                 WHEN regexp_matches(column_type, '^(double|float|decimal|real|numeric)') THEN 'number' ELSE 'string' END AS logical
  FROM gloss.columns WHERE schema_name = of),
-- The standard takes a pattern on a text, limits as numbers on a number and as texts on a date or time; a unit is no property of its own.
col AS (
  SELECT c.schema_name, c.object_name, list(json_merge_patch('{}', json_object(
           'name', c.column_name, 'physicalType', c.column_type, 'logicalType', c.logical, 'description', s.s->>'description',
           'required', CASE WHEN json_type(s.s->'required') = 'BOOLEAN' THEN (s.s->>'required')::BOOLEAN ELSE false END,
           'primaryKey', CASE WHEN list_contains((t.s->'key')::VARCHAR[], c.column_name) THEN true END,
           'primaryKeyPosition', list_position((t.s->'key')::VARCHAR[], c.column_name),
           'enum', to_json(list_transform(from_json(s.s->'allowed_values', '["JSON"]'),
                                          lambda v: json_merge_patch('{}', json_object('value', v, 'label', s.s->'codes'->>(v->>'$'))))),
           'classification', s.s->>'classification', 'transformLogic', s.s->>'derivation',
           -- what the standard has no place for: the unit and how the column is read
           'customProperties', nullif(to_json(list_filter(list_transform(['unit', 'role', 'additivity', 'empty_means'],
               lambda p: CASE WHEN s.s->>p IS NOT NULL THEN json_object('property', p, 'value', s.s->>p) END), lambda x: x IS NOT NULL))::VARCHAR, '[]')::JSON,
           'logicalTypeOptions', nullif(json_merge_patch('{}', CASE
               WHEN c.logical = 'string' THEN json_object('pattern', s.s->>'pattern')
               WHEN c.logical IN ('integer', 'number') THEN json_object('minimum', TRY_CAST(s.s->>'minimum' AS DOUBLE), 'maximum', TRY_CAST(s.s->>'maximum' AS DOUBLE))
               WHEN c.logical IN ('date', 'timestamp', 'time') THEN json_object('minimum', CASE WHEN json_type(s.s->'minimum') <> 'OBJECT' THEN s.s->>'minimum' END,
                                                                    'maximum', CASE WHEN json_type(s.s->'maximum') <> 'OBJECT' THEN s.s->>'maximum' END)
               ELSE '{}' END)::VARCHAR, '{}')::JSON))
         ORDER BY c.column_order) AS properties,
         any_value(c.kind) AS kind
  FROM typed c LEFT JOIN said s USING (schema_name, object_name, column_name)
  LEFT JOIN said t ON (t.schema_name, t.object_name, t.column_name) = (c.schema_name, c.object_name, '')
  WHERE c.part = '' GROUP BY ALL),
tbl AS (
  SELECT col.schema_name, list(json_merge_patch('{}', json_object('name', col.object_name, 'physicalType', col.kind, 'logicalType', 'object',
           'dataGranularityDescription', t.s->>'grain', 'properties', col.properties,
           'quality', (SELECT json_group_array(json_merge_patch('{}', json_object('type', 'sql', 'description', k.rule, 'severity', k.severity, 'dimension', k.dimension, 'query', k.sql, 'mustBe', 0)))
                       FROM gloss.checks(of) k WHERE EXISTS (FROM gloss.upstream(k.schema_name, k.object_name, of_part := k.part) r
                         WHERE (r.schema_name, r.part, r.object_name) = (col.schema_name, '', col.object_name))))) ORDER BY col.object_name) AS schema
  FROM col LEFT JOIN said t ON (t.schema_name, t.object_name, t.column_name) = (col.schema_name, col.object_name, '') GROUP BY ALL)
SELECT c.schema_name, json_merge_patch('{}', json_object(
         'apiVersion', 'v3.2.0', 'kind', 'DataContract', 'id', c.schema_name, 'name', c.schema_name, 'version', '1.0.0',
         'status', (SELECT status FROM gloss._lib.accepted(of)),
         'description', json_object('purpose', c.s->>'purpose', 'usage', c.s->>'usage', 'limitations', c.s->>'limitations'),
         'team', json_object('members', json_array(json_object('username', c.s->>'owner', 'role', 'owner'))),
         'slaProperties', c.s->'sla', 'schema', tbl.schema)) AS document
FROM said c LEFT JOIN tbl USING (schema_name) WHERE c.object_name = '';
