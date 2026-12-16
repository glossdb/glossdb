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
WITH n AS (SELECT object_id, any_value(part) AS part, arg_max(object_name, begin_snapshot) AS object_name
           FROM gloss._lib.named WHERE schema_name = of AND schema_id IN (SELECT schema_id FROM gloss.schemas) GROUP BY 1),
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
  WHERE EXISTS (FROM gloss._lib.tables o WHERE (o.schema_name, o.part, o.object_name) = (of, c.part, c.object_name))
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
                 UNION SELECT '', gloss._lib.asked(t.value).object_name, '', 'key' FROM f t JOIN f k USING (part, object_name, column_name)
                 WHERE t.column_name = '' AND t.property = 'table' AND k.property = 'key'
                   AND gloss._lib.asked(t.value).schema_name = of AND gloss._lib.asked(t.value).part = '') GROUP BY ALL) b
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


-- 2. The graph, column by column. (Who depends on whom: gloss.upstream and gloss.downstream.)
-- The tables and views each of these views reads: those its text names, and those named in the texts of the macros on
-- the way, which polyglot reads in place of the calls. The macros are rows too.
CREATE MACRO gloss._lib.named_by(things) AS TABLE
WITH RECURSIVE n(thing, needs) AS (
  SELECT thing, needs FROM gloss_model.edge WHERE relationship = 'reads' AND thing IN (SELECT unnest(things))
  UNION
  SELECT n.thing, e.needs FROM n JOIN gloss_model.edge e ON e.thing = n.needs WHERE n.needs.kind LIKE '% macro')
FROM n;

-- Lineage, one step, as gloss_model.column_edge holds it: for the views given, each output column with the columns its
-- value comes from, and the columns that decide which rows the view has.
-- `gone`: columns tables no longer have, to read a view as if they were still there (gloss.broken_views).
-- The server's function `gloss_lineage` reads the view's text as DuckLake keeps it, given the columns of what it
-- names and the texts of the macros. The server keeps the result in its model and reads a view again when
-- it or something below it is defined anew; the reads follow the model. A view that reads no table or view
-- of the lake (a build view over a file) is where its columns end: each names the view itself with no column.
CREATE MACRO gloss._lib.step(things, gone := CAST([] AS STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, column_name VARCHAR, column_type VARCHAR)[])) AS TABLE
WITH n AS MATERIALIZED (FROM gloss._lib.named_by(things)),
known AS (
  SELECT gloss._lib.thing(schema_name, part, object_name, 'table') AS thing,
         json_object('schema_name', schema_name, 'part', part, 'object_name', object_name, 'columns', list({'name': column_name, 'type': column_type} ORDER BY column_order)) AS is
  FROM (SELECT schema_name, part, object_name, column_name, column_type, column_order FROM gloss.columns
        UNION ALL SELECT g.schema_name, g.part, g.object_name, g.column_name, g.column_type, NULL FROM (SELECT unnest(gone) AS g))
  WHERE gloss._lib.thing(schema_name, part, object_name, 'table') IN (SELECT needs FROM n)
  GROUP BY schema_name, part, object_name
  UNION ALL
  SELECT o.thing, json_object('schema_name', o.schema_name, 'part', o.part, 'object_name', o.object_name, 'kind', o.kind, 'forms', list({'parameters': coalesce(p.names, []),
           'query': CASE i.type WHEN 'scalar' THEN 'SELECT ' ELSE '' END || i.sql}))
  FROM gloss._lib.here o JOIN __ducklake_metadata_lake.ducklake_macro_impl i ON i.macro_id = o.object_id
  LEFT JOIN (SELECT macro_id, impl_id, list(parameter_name ORDER BY column_id) AS names FROM __ducklake_metadata_lake.ducklake_macro_parameters GROUP BY 1, 2) p USING (macro_id, impl_id)
  WHERE o.thing IN (SELECT needs FROM n)
  GROUP BY o.thing, o.schema_name, o.part, o.object_name, o.kind),
k AS (SELECT n.thing, to_json(list(k.is))::VARCHAR AS named, bool_or(n.needs.kind = 'table or view') AS reads_tables
      FROM n JOIN known k ON k.thing = n.needs GROUP BY 1),
-- a table named in a string (`query_table('…')`) is one the view reads, and which it is not followed
a AS MATERIALIZED (SELECT thing, a, reads_tables OR coalesce((a->>'by_string')::BOOLEAN, false) AS reads_tables FROM (
                   SELECT o.thing, gloss_lineage(v.sql, coalesce(k.named, '[]'))::JSON AS a, coalesce(k.reads_tables, false) AS reads_tables
                   FROM gloss._lib.here o JOIN __ducklake_metadata_lake.ducklake_view v ON v.view_id = o.object_id AND v.end_snapshot IS NULL
                   LEFT JOIN k USING (thing) WHERE o.thing IN (SELECT unnest(things)))),
e AS (SELECT thing, unnest(from_json(a->'edges', '[{"column_name": "VARCHAR", "basis": "VARCHAR", "made_by": "VARCHAR", "needs": {"schema_name": "VARCHAR", "part": "VARCHAR", "object_name": "VARCHAR"}, "in_column": "VARCHAR"}]')) AS e, reads_tables FROM a)
-- a column is named as the engine names it in the view, whatever case the query wrote it in
SELECT DISTINCT e.thing, coalesce(c.column_name, e.e.column_name) AS column_name, e.e.basis AS basis, e.e.made_by AS made_by,
       CASE WHEN e.e.basis = 'not read' THEN NULL WHEN e.e.needs.object_name IS NULL THEN e.thing
            ELSE gloss._lib.thing(e.e.needs.schema_name, e.e.needs.part, e.e.needs.object_name, 'table') END AS needs, e.e.in_column AS in_column
FROM e LEFT JOIN gloss_model.column c ON c.thing = e.thing AND lower(c.column_name) = lower(e.e.column_name)
WHERE e.reads_tables OR e.e.basis <> 'not read'
UNION ALL
SELECT thing, '', 'not read', a->>'error', NULL, NULL FROM a WHERE a->>'error' IS NOT NULL
UNION ALL
-- a row more or less in what it reads is one more or less in it, or another figure (`count(*)`), whichever columns it names
SELECT thing, '', 'rows', 'read', needs, '*' FROM n WHERE needs.kind = 'table or view'
UNION ALL
-- a column the engine gives a view of lake tables and the reading of its query does not list (PIVOT, COLUMNS(), a
-- struct's star): its sources are not known, and it says so. A view that reads nothing of the lake (a file, a function,
-- values): each column the engine gives it ends there
SELECT a.thing, c.column_name, CASE WHEN a.reads_tables THEN 'not read' ELSE 'value' END,
       CASE WHEN a.reads_tables THEN 'value of a column the reading of the query does not list' ELSE 'outside the lake' END, CASE WHEN NOT a.reads_tables THEN a.thing END, NULL
FROM a JOIN gloss_model.column c USING (thing)
WHERE a.a->>'error' IS NULL AND NOT (a.reads_tables AND list_contains(list_transform(from_json(a.a->'columns', '["VARCHAR"]'), lambda x: lower(x)), lower(c.column_name)));

-- The model's column edges, and those of the tables the server fills: such a column is the one of the same name of the
-- view that fills it. Where that view reads nothing of the lake the column ends at the table, as it was delivered.
CREATE VIEW gloss._lib.column_edge AS
FROM gloss_model.column_edge
UNION ALL
SELECT e.thing, t.column_name, 'value', 'direct', e.needs, v.column_name
FROM gloss_model.edge e JOIN gloss_model.column v ON v.thing = e.needs
JOIN gloss._lib.here o ON o.thing = e.thing
JOIN __ducklake_metadata_lake.ducklake_column t ON t.table_id = o.object_id AND t.end_snapshot IS NULL AND t.parent_column IS NULL AND lower(t.column_name) = lower(v.column_name)
WHERE e.relationship = 'filled by' AND e.needs NOT IN (SELECT thing FROM gloss_model.column_edge WHERE made_by = 'outside the lake')
UNION ALL
SELECT thing, '', 'rows', 'direct', needs, '*' FROM gloss_model.edge
WHERE relationship = 'filled by' AND needs NOT IN (SELECT thing FROM gloss_model.column_edge WHERE made_by = 'outside the lake');

-- Where the columns of a view or of a table the server fills come from: for each the columns of tables its value is
-- made from, through everything between and across schemas (`basis` 'value'); and, with no column name, the columns of
-- tables that decide which rows it has, its own joins, filters and groups and those of what it reads (`basis` 'rows'),
-- and `*` for each table whose rows it reads.
-- `distance`: the views and tables on the shortest way, 1 for what the view reads itself or through a macro. A column ends at a table nothing of
-- the lake fills, or at a view that makes it from constants or reads it from a file (`in_column` NULL). `basis` 'not read': a view on the way (`in_schema`, `in_part`,
-- `in_object`) with a place that is not followed to a table, the place in `in_column`.
-- For a view in a part: gloss.column_lineage('<schema>', '<view>', of_part := '_checks').
CREATE MACRO gloss.column_lineage(of, of_view, of_part := '') AS TABLE
WITH RECURSIVE s AS MATERIALIZED (FROM gloss._lib.asked_for(of, of_part, of_view, of_kind := 'table')),
h AS MATERIALIZED (SELECT * FROM gloss._lib.column_edge WHERE thing IN (
  FROM s UNION ALL SELECT gloss._lib.thing(schema_name, part, object_name, kind) FROM gloss.upstream(of, of_view, of_part := of_part, of_kind := 'table'))),
w(column_name, basis, needs, in_column, distance) USING KEY (column_name, basis, needs, in_column) AS (
  SELECT DISTINCT column_name, basis, needs, in_column, 1 FROM h WHERE thing IN (FROM s) AND basis <> 'not read'
  UNION
  -- through a view: its column's value sources carry on; what decides its rows decides the rows above
  SELECT n.* FROM (
    SELECT CASE WHEN h.basis = 'rows' THEN '' ELSE w.column_name END AS column_name, CASE WHEN h.basis = 'rows' THEN 'rows' ELSE w.basis END AS basis, h.needs, h.in_column, min(w.distance) + 1 AS distance
    FROM w JOIN h ON h.thing = w.needs AND (h.basis = 'rows' OR (h.basis = 'value' AND h.column_name = w.in_column))
    WHERE w.in_column IS NOT NULL GROUP BY 1, 2, 3, 4) n
  LEFT JOIN recurring.w r ON (r.column_name, r.basis, r.needs) = (n.column_name, n.basis, n.needs) AND r.in_column IS NOT DISTINCT FROM n.in_column
  WHERE r.distance IS NULL)
SELECT w.column_name, w.basis, o.schema_name AS in_schema, o.part AS in_part, o.object_name AS in_object, w.in_column, w.distance
FROM w JOIN gloss._lib.here o ON o.thing = w.needs
WHERE w.in_column IS NULL OR (o.kind = 'table' AND NOT EXISTS (FROM h WHERE h.thing = w.needs AND h.column_name = CASE w.in_column WHEN '*' THEN '' ELSE w.in_column END))
UNION ALL
SELECT DISTINCT h.column_name, 'not read', o.schema_name, o.part, o.object_name, h.made_by, NULL FROM h JOIN gloss._lib.here o USING (thing) WHERE h.basis = 'not read';

-- What rests on a column of a table: the columns of views, and of the tables they fill, whose value is made from it,
-- through everything between and across schemas (`basis` 'value'); and, with no column name, those whose rows it decides (`basis` 'rows').
-- A column of a view is asked the same way, by the view and its column. `basis` 'not read', once per view: a view
-- above with a place that is not followed to a table; whether it depends is in its query.
CREATE MACRO gloss.column_impact(of, of_table, of_column, of_part := '') AS TABLE
WITH RECURSIVE s AS MATERIALIZED (FROM gloss._lib.asked_for(of, of_part, of_table, of_kind := 'table', of_column := of_column)),
h AS MATERIALIZED (SELECT * FROM gloss._lib.column_edge WHERE thing IN (
  SELECT gloss._lib.thing(schema_name, part, object_name, kind) FROM gloss.downstream(of, of_table, of_part := of_part, of_kind := 'table'))),
w(thing, column_name, basis, distance) USING KEY (thing, column_name, basis) AS (
  SELECT DISTINCT thing, column_name, basis, 1 FROM h WHERE needs IN (FROM s) AND in_column = of_column
  UNION
  -- what reads a dependent column depends by value or by rows; what reads something whose rows depend, by rows
  SELECT n.* FROM (
    SELECT h.thing, CASE WHEN w.basis = 'rows' OR h.basis = 'rows' THEN '' ELSE h.column_name END AS column_name,
           CASE WHEN w.basis = 'rows' OR h.basis = 'rows' THEN 'rows' ELSE 'value' END AS basis, min(w.distance) + 1 AS distance
    FROM w JOIN h ON h.needs = w.thing AND h.in_column IS NOT NULL AND (w.basis = 'rows' OR h.in_column = w.column_name)
    GROUP BY 1, 2, 3) n
  LEFT JOIN recurring.w r ON (r.thing, r.column_name, r.basis) = (n.thing, n.column_name, n.basis) WHERE r.distance IS NULL)
SELECT o.schema_name, o.part, o.object_name, w.column_name, w.basis, w.distance FROM w JOIN gloss._lib.here o USING (thing)
UNION ALL
SELECT DISTINCT o.schema_name, o.part, o.object_name, '', 'not read', NULL FROM h JOIN gloss._lib.here o USING (thing) WHERE h.basis = 'not read';

-- The stated key of each table and output of a source or contract: the columns that say which thing a row is
-- about. An output states it on itself; a table has the key of the view that fills it.
CREATE MACRO gloss._lib.keys(of) AS TABLE
WITH f AS (FROM gloss.facts(of) WHERE column_name = '' AND object_name <> '' AND json_type(value) = 'ARRAY')
SELECT object_name, TRY_CAST(value AS VARCHAR[]) AS key FROM f WHERE part = '' AND property = 'key'
UNION
SELECT gloss._lib.asked(t.value).object_name, TRY_CAST(k.value AS VARCHAR[]) FROM f t JOIN f k USING (part, object_name)
WHERE t.property = 'table' AND k.property = 'key' AND gloss._lib.asked(t.value).schema_name = of AND gloss._lib.asked(t.value).part = '';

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
WITH o AS (SELECT object_name, kind FROM gloss._lib.tables WHERE schema_name = of AND part = ''),
f AS (SELECT object_name, column_name, property, value->>'$' AS said FROM gloss.facts(of) WHERE part = ''),
named AS (SELECT DISTINCT o.object_name, e.in_column FROM gloss_model.column_edge e JOIN gloss._lib.here o ON o.thing = e.needs
          WHERE o.schema_name = of AND o.part = '' AND e.thing.part <> '_rows' AND e.in_column <> ''),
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
-- a load, a row view the engine refused. An outcome without an error ends a row view's refusal, and the lake shows
-- the view: such a row is not listed.
CREATE MACRO gloss.results(of) AS TABLE
SELECT schema_name, kind, part, object_name, column_name, measure,
       arg_max_null(value, built_snapshot_id) AS value, arg_max_null(error, built_snapshot_id) AS error, max(built_snapshot_id) AS built_snapshot_id
FROM gloss._lib.rows(of, 'result') GROUP BY ALL HAVING kind <> 'filters' OR error IS NOT NULL;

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
  SELECT n.thing, t.object_id AS table_id, t.schema_name, t.part, t.object_name
  FROM gloss._lib.named_by((SELECT coalesce(list(thing), []) FROM gloss._lib.here WHERE kind = 'view' AND schema_name = of)) n
  JOIN gloss._lib.here t ON t.kind = 'table' AND t.thing = n.needs),
gone AS MATERIALIZED (
  SELECT DISTINCT r.table_id, r.schema_name, r.part, r.object_name, c.column_name, c.column_type, c.end_snapshot AS snapshot_id,
         (SELECT n.column_name FROM __ducklake_metadata_lake.ducklake_column n
          WHERE n.table_id = c.table_id AND n.column_id = c.column_id AND n.begin_snapshot = c.end_snapshot) AS renamed_to
  FROM __ducklake_metadata_lake.ducklake_column c JOIN reads r USING (table_id)
  WHERE c.end_snapshot IS NOT NULL AND c.parent_column IS NULL
    AND NOT EXISTS (FROM __ducklake_metadata_lake.ducklake_column l WHERE l.table_id = c.table_id AND l.end_snapshot IS NULL AND l.column_name = c.column_name))
SELECT DISTINCT v.schema_name, v.part, v.object_name, g.schema_name AS in_schema, g.part AS in_part, g.object_name AS in_object,
       g.column_name, g.renamed_to, g.snapshot_id, n.author, n.commit_message AS reason
FROM gone g
-- only the views over a table that lost a column are read
JOIN gloss._lib.step((SELECT coalesce(list(DISTINCT thing), []) FROM reads WHERE table_id IN (SELECT table_id FROM gone)),
       gone := (SELECT coalesce(list({'schema_name': schema_name, 'part': part, 'object_name': object_name, 'column_name': column_name, 'column_type': column_type}), []) FROM gone)) h
  ON h.needs = gloss._lib.thing(g.schema_name, g.part, g.object_name, 'table') AND h.in_column = g.column_name
JOIN gloss._lib.here v ON v.thing = h.thing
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
         + (SELECT count(*) FROM gloss._lib.tables o WHERE o.schema_name = of AND o.part = '' AND o.snapshot_id > a.accepted_snapshot) AS changed_since,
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
