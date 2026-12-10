-- Reads over DuckLake's own record and our metadata. Nothing here is stored.
-- The columns of each live table and view, in order. DuckLake records a table's columns and not a view's: those are
-- the engine's, as it binds the view now. A view the engine no longer accepts has none here.
-- The engine names a part of a schema by the part alone (`_checks`) and says whose it is in duckdb_schemas().
-- The engine binds only the views a read names, when the read names them the way it can use: `object_name = '…'`,
-- `kind = 'table'` as conditions of their own joined by AND, with values or a macro's parameters. A row comparison
-- (`(schema_name, object_name) = (…)`), a join or a condition on `schema_name` does not reach it, and it binds
-- every view of the lake (measured: 1 ms per view).
CREATE VIEW gloss.column AS
SELECT o.schema_name, o.part, o.object_name, c.column_name, c.column_order, c.column_type, 'table' AS kind
FROM __ducklake_metadata_lake.ducklake_column c JOIN gloss.object o ON o.object_id = c.table_id
WHERE c.end_snapshot IS NULL AND c.parent_column IS NULL AND o.live
UNION ALL
SELECT c.schema_name, c.part, c.object_name, c.column_name, c.column_index, lower(c.data_type), 'view'
FROM (SELECT coalesce(s.parent_schema, c.schema_name) AS schema_name, CASE WHEN s.parent_schema IS NULL THEN '' ELSE c.schema_name END AS part,
             c.table_name AS object_name, c.column_name, c.column_index, c.data_type
      FROM duckdb_columns() c JOIN duckdb_schemas() s ON s.oid = c.schema_oid WHERE c.database_name = 'lake') c
WHERE EXISTS (FROM gloss.object o WHERE o.live AND o.kind = 'view' AND o.schema_name = c.schema_name AND o.part = c.part AND o.object_name = c.object_name);

-- Every comment ever stated on a table or view or on a column of either, by name: DuckLake's record.
CREATE VIEW gloss.comment AS
SELECT o.schema_name, o.part, o.object_name, '' AS column_name, t.begin_snapshot AS snapshot_id, t.value AS comment
FROM __ducklake_metadata_lake.ducklake_tag t JOIN gloss.object o ON o.object_id = t.object_id WHERE t.key = 'comment'
UNION ALL
SELECT o.schema_name, o.part, o.object_name, c.column_name, t.begin_snapshot, t.value
FROM __ducklake_metadata_lake.ducklake_column_tag t JOIN gloss.object o ON o.object_id = t.table_id
JOIN (SELECT table_id, column_id, arg_max(column_name, begin_snapshot) AS column_name
      FROM __ducklake_metadata_lake.ducklake_column GROUP BY 1, 2) c USING (table_id, column_id)
WHERE t.key = 'comment'
UNION ALL
SELECT o.schema_name, o.part, o.object_name, t.column_name, t.begin_snapshot, t.value
FROM __ducklake_metadata_lake.ducklake_view_column_tag t JOIN gloss.object o ON o.object_id = t.view_id WHERE t.key = 'comment';

-- What is stated on a table, a view or a column: the newest comment under a name that exists, one row per key,
-- with who and why. A comment that is not a JSON object is a description in plain words. No column is asked for
-- here, so no view is bound: the graph reads this.
CREATE VIEW gloss.stated AS
WITH c AS NOT MATERIALIZED (
  SELECT c.schema_name, c.part, c.object_name, c.column_name, c.snapshot_id,
         CASE WHEN c.comment IS NULL THEN '{}' WHEN coalesce(TRY(json_type(c.comment)), '') = 'OBJECT' THEN c.comment ELSE json_object('description', c.comment)::VARCHAR END AS stated
  FROM (FROM gloss.comment QUALIFY row_number() OVER (PARTITION BY schema_name, part, object_name, column_name ORDER BY snapshot_id DESC) = 1) c
  JOIN gloss.object o ON o.live AND o.schema_name = c.schema_name AND o.part = c.part AND o.object_name = c.object_name)
-- the keys are unpacked in the select list: through `json_each` beside the rows no filter of a reader passes
SELECT c.schema_name, c.part, c.object_name, c.column_name, c.property, c.value,
       c.snapshot_id, n.author, n.commit_message AS reason
FROM (SELECT c.*, unnest(json_keys(c.stated)) AS property,
             unnest(list_transform(json_keys(c.stated), lambda k: json_extract(c.stated, '$."' || replace(k, '"', '\"') || '"'))) AS value
      FROM c) c
JOIN __ducklake_metadata_lake.ducklake_snapshot_changes n USING (snapshot_id);

-- A fact as it stands: what is stated, without the facts on a column that is no longer there. On a view the engine
-- no longer accepts no column is known, so its facts stand. Whether a column is there is asked only for a fact on a
-- column, and by joins on the plain names. For a view's column the engine has to bind the view: a read that names
-- the view binds that one; a read by schema or over the lake binds every view of the lake (gloss.column).
CREATE VIEW gloss.object_fact AS
SELECT c.* FROM gloss.stated c WHERE c.column_name = ''
UNION ALL
SELECT c.* FROM gloss.stated c
LEFT JOIN gloss.column n ON n.schema_name = c.schema_name AND n.part = c.part AND n.object_name = c.object_name AND n.column_name = c.column_name
LEFT JOIN (SELECT DISTINCT schema_name, part, object_name FROM gloss.column) h
  ON h.schema_name = c.schema_name AND h.part = c.part AND h.object_name = c.object_name
WHERE c.column_name <> '' AND (n.column_name IS NOT NULL OR h.object_name IS NULL);

-- The stated key of a table or an output: the columns that say which thing a row is about. An output states it
-- on itself; a table has the key of the view that fills it.
CREATE VIEW gloss.key_now AS
SELECT schema_name, object_name, TRY_CAST(value AS VARCHAR[]) AS key FROM gloss.object_fact
WHERE part = '' AND column_name = '' AND object_name <> '' AND property = 'key' AND json_type(value) = 'ARRAY'
UNION
SELECT t.value->>0, t.value->>-1, TRY_CAST(k.value AS VARCHAR[])
FROM gloss.object_fact t JOIN gloss.object_fact k USING (schema_name, part, object_name, column_name)
WHERE t.property = 'table' AND k.property = 'key' AND t.column_name = '' AND t.object_name <> ''
  AND json_type(t.value) = 'ARRAY' AND json_type(k.value) = 'ARRAY' AND (json_array_length(t.value) = 2 OR t.value->>1 = '');

-- A rule a stated fact brings: the rows of a column that break it. One macro per property that has one.
-- `stated` is the comment's value; where it names another column of the row ({"column": ...}), `r` holds that column.
CREATE MACRO gloss.bound(stated, r) AS CASE WHEN json_type(stated) = 'OBJECT' THEN to_json(r)->>(stated->>'column') ELSE stated->>'$' END;
-- Two values are compared as numbers where both are numbers (1 and 1.00 are the same, 2.5 is not 3), as given otherwise.
CREATE MACRO gloss.number(x) AS TRY_CAST(x::VARCHAR AS DOUBLE);
CREATE MACRO gloss.same(a, b) AS coalesce(gloss.number(a) = gloss.number(b), a::VARCHAR = b::VARCHAR);
CREATE MACRO gloss.breaks_required(v, stated, r := NULL) AS v IS NULL AND CASE WHEN json_type(stated) = 'OBJECT'
  THEN gloss.same(to_json(r)->>(stated->'when'->>'column'), stated->'when'->>'is') ELSE stated::BOOLEAN END;
CREATE MACRO gloss.breaks_allowed_values(v, stated, r := NULL) AS v IS NOT NULL
  AND NOT list_bool_or(list_transform(stated::VARCHAR[], lambda x: gloss.same(x, v)));
CREATE MACRO gloss.breaks_minimum(v, stated, r := NULL) AS
  coalesce(gloss.number(v) < gloss.number(gloss.bound(stated, r)), v < cast_to_type(gloss.bound(stated, r), v));
CREATE MACRO gloss.breaks_maximum(v, stated, r := NULL) AS
  coalesce(gloss.number(v) > gloss.number(gloss.bound(stated, r)), v > cast_to_type(gloss.bound(stated, r), v));
CREATE MACRO gloss.breaks_pattern(v, stated, r := NULL) AS NOT regexp_matches(v::VARCHAR, stated->>'$');
-- A relationship reads another table, so the row view holds it as a query of its own and no macro: the table a
-- stated `references` names, by its parts.
CREATE MACRO gloss.referenced(stated) AS {
  'schema_name': string_split(stated->>'table', '.')[1],
  'part': CASE WHEN len(string_split(stated->>'table', '.')) > 2 THEN string_split(stated->>'table', '.')[2] ELSE '' END,
  'object_name': string_split(stated->>'table', '.')[-1]};

-- For people and agents: each check with its rule, and the statement that gives its state when it is run.
-- Add AT (VERSION => n) after the name for its state at an earlier snapshot.
CREATE VIEW gloss.check_state AS
SELECT f.schema_name, f.part, f.object_name, f.value->>'rule' AS rule, f.value->>'severity' AS severity, f.value->>'dimension' AS dimension,
       'SELECT count(*) AS rows_found FROM ' || gloss.sql_name(f.schema_name, f.part, f.object_name) AS sql
FROM gloss.object_fact f WHERE f.property = 'check' AND f.column_name = '' AND f.object_name <> '';

-- The graph: who reads whom. One row per live view and each table or view its text names, from the engine's
-- parser. A name without a schema is in the view's own; a first part that is no catalog is a schema with a part
-- (`<schema>._build.<view>`). A row view of ours reads its table and the tables of its relationships; its text is not parsed.
CREATE VIEW gloss.edge AS
FROM (
SELECT o.schema_name, o.part, o.object_name,
       CASE WHEN n.c NOT IN ('', 'lake') THEN n.c WHEN n.s <> '' THEN n.s ELSE o.schema_name END AS in_schema,
       CASE WHEN n.c NOT IN ('', 'lake') THEN n.s WHEN n.s <> '' THEN '' ELSE o.part END AS in_part, n.n AS in_object
FROM gloss.object o JOIN __ducklake_metadata_lake.ducklake_view v ON v.view_id = o.object_id AND v.end_snapshot IS NULL,
     LATERAL (SELECT t.value->>'catalog_name' AS c, t.value->>'schema_name' AS s, t.value->>'table_name' AS n
              FROM json_tree(json_serialize_sql(v.sql)::JSON) t WHERE t.type = 'OBJECT' AND t.value->>'type' = 'BASE_TABLE') n
WHERE o.live AND o.schema_name <> 'gloss' AND NOT (o.part = '_checks' AND o.object_name LIKE '%\_checked' ESCAPE '\')) e
-- a name the parser gives that is no table or view of the lake is a name inside the query (a WITH clause)
WHERE EXISTS (FROM gloss.object x WHERE x.live AND (x.schema_name, x.part, x.object_name) = (e.in_schema, e.in_part, e.in_object))
UNION ALL
SELECT schema_name, part, object_name, schema_name, '', regexp_replace(object_name, '_checked$', '')
FROM gloss.object WHERE live AND kind = 'view' AND part = '_checks' AND object_name LIKE '%\_checked' ESCAPE '\'
UNION ALL
-- and the tables its stated relationships name (as stated: a relationship on a column that is gone leaves its edge)
SELECT f.schema_name, '_checks', f.object_name || '_checked', gloss.referenced(f.value).schema_name, gloss.referenced(f.value).part, gloss.referenced(f.value).object_name
FROM gloss.stated f WHERE f.property = 'references' AND f.part = '' AND f.column_name <> '' AND json_type(f.value) = 'OBJECT';

-- The graph, followed to the end: everything a view reads, through every view between, and the view itself.
-- The edges are worked out once per query; every question about what depends on what is a join on this.
CREATE VIEW gloss.reads AS
WITH RECURSIVE e AS MATERIALIZED (FROM gloss.edge), r AS (
  FROM e
  UNION
  SELECT r.schema_name, r.part, r.object_name, e.in_schema, e.in_part, e.in_object
  FROM r JOIN e ON (e.schema_name, e.part, e.object_name) = (r.in_schema, r.in_part, r.in_object))
FROM r
UNION ALL
SELECT schema_name, part, object_name, schema_name, part, object_name FROM gloss.object WHERE live AND kind = 'view' AND schema_name <> 'gloss';

-- Lineage, one hop, worked out when read and stored nowhere: for the views given by their ids, each output column
-- with the columns its value comes from (`basis` 'value', `made_by`: direct, expression, aggregation, …) and, with
-- no column name, the columns that decide which rows the view has (`basis` 'rows', `made_by`: join, filter, group, …).
-- `gone`: columns tables no longer have, to read a view as if they were still there (gloss.column_gone).
-- A source is named by its place in the lake. The server's function `gloss_lineage` reads the view's text as
-- DuckLake keeps it, given the columns of what the view names. A view it cannot read has one row, `basis` 'not read',
-- with the reason in `made_by`; so has a column it could follow only to a name inside the query.
CREATE MACRO gloss.hop(ids, gone := CAST([] AS STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, column_name VARCHAR, column_type VARCHAR)[])) AS TABLE
WITH v AS (SELECT o.schema_name, o.part, o.object_name, w.sql
           FROM gloss.object o JOIN __ducklake_metadata_lake.ducklake_view w ON w.view_id = o.object_id AND w.end_snapshot IS NULL
           WHERE o.live AND list_contains(ids, o.object_id)),
-- everything each of them reads, through every view between: a table with its columns as DuckLake records them,
-- a view with its text. The function works a view's columns out from that; the engine is not asked to bind one.
k AS (SELECT schema_name, part, object_name, list({'name': column_name, 'type': column_type} ORDER BY column_order) AS columns
      FROM (SELECT schema_name, part, object_name, column_name, column_type, column_order FROM gloss.column WHERE kind = 'table'
            UNION ALL SELECT g.schema_name, g.part, g.object_name, g.column_name, g.column_type, NULL FROM (SELECT unnest(gone) AS g))
      GROUP BY ALL),
t AS (SELECT r.schema_name, r.part, r.object_name,
             to_json(list(CASE WHEN o.kind = 'view'
                               THEN json_object('schema_name', o.schema_name, 'part', o.part, 'object_name', o.object_name, 'sql', w.sql)
                               ELSE json_object('schema_name', o.schema_name, 'part', o.part, 'object_name', o.object_name, 'columns', k.columns) END))::VARCHAR AS tables
      FROM gloss.reads r SEMI JOIN v ON (v.schema_name, v.part, v.object_name) = (r.schema_name, r.part, r.object_name)
      JOIN gloss.object o ON o.live AND (o.schema_name, o.part, o.object_name) = (r.in_schema, r.in_part, r.in_object)
      LEFT JOIN __ducklake_metadata_lake.ducklake_view w ON o.kind = 'view' AND w.view_id = o.object_id AND w.end_snapshot IS NULL
      LEFT JOIN k ON o.kind = 'table' AND (k.schema_name, k.part, k.object_name) = (o.schema_name, o.part, o.object_name)
      WHERE (r.in_schema, r.in_part, r.in_object) <> (r.schema_name, r.part, r.object_name) GROUP BY ALL),
a AS MATERIALIZED (SELECT v.schema_name, v.part, v.object_name, gloss_lineage(v.sql, coalesce(t.tables, '[]'))::JSON AS a
                   FROM v LEFT JOIN t USING (schema_name, part, object_name))
SELECT schema_name, part, object_name, c->>'name' AS column_name, 'value' AS basis, c->>'made_by' AS made_by,
       f->>'schema_name' AS in_schema, f->>'part' AS in_part, f->>'object_name' AS in_object, f->>'column_name' AS in_column
FROM a, unnest(from_json(a->'columns', '["JSON"]')) AS x(c), unnest(from_json(c->'from', '["JSON"]')) AS y(f)
WHERE f->>'schema_name' IS NOT NULL
UNION ALL
SELECT schema_name, part, object_name, '', 'rows', r->>'used_in', r->>'schema_name', r->>'part', r->>'object_name', r->>'column_name'
FROM a, unnest(from_json(a->'rows', '["JSON"]')) AS x(r) WHERE r->>'schema_name' IS NOT NULL
UNION ALL
SELECT schema_name, part, object_name, '', 'not read', a->>'error', NULL, NULL, NULL, NULL FROM a WHERE a->>'error' IS NOT NULL
UNION ALL
SELECT DISTINCT schema_name, part, object_name, c->>'name', 'not read', 'the lineage stops at ' || (f->>'stops_at') || ' inside the query', NULL, NULL, NULL, NULL
FROM a, unnest(from_json(a->'columns', '["JSON"]')) AS x(c), unnest(from_json(c->'from', '["JSON"]')) AS y(f) WHERE f->>'stops_at' IS NOT NULL
UNION ALL
SELECT DISTINCT schema_name, part, object_name, '', 'not read', 'the lineage stops at ' || (r->>'stops_at') || ' inside the query', NULL, NULL, NULL, NULL
FROM a, unnest(from_json(a->'rows', '["JSON"]')) AS x(r) WHERE r->>'stops_at' IS NOT NULL;

-- Where a view's columns come from: for each output column the columns of tables its value is made from, through
-- every view between and across schemas (`basis` 'value'); and, with no column name, the columns of tables that
-- decide which rows it has, its own joins, filters and groups and those of the views it reads (`basis` 'rows').
-- `hops`: the views on the shortest way. A view on the way that could not be read, or a column of one, is listed with
-- `basis` 'not read': the view in `in_schema`, `in_part`, `in_object`, the reason in `in_column`.
-- For a view in a part: gloss.lineage('<schema>', '<view>', of_part := '_checks').
CREATE MACRO gloss.lineage(of, of_view, of_part := '') AS TABLE
WITH RECURSIVE h AS MATERIALIZED (FROM gloss.hop((
  SELECT list(o.object_id) FROM gloss.reads r JOIN gloss.object o
    ON o.live AND o.kind = 'view' AND (o.schema_name, o.part, o.object_name) = (r.in_schema, r.in_part, r.in_object)
  WHERE (r.schema_name, r.part, r.object_name) = (of, of_part, of_view)))),
w AS (
  SELECT column_name, basis, in_schema, in_part, in_object, in_column, 1 AS hops FROM h
  WHERE (schema_name, part, object_name) = (of, of_part, of_view) AND basis <> 'not read'
  UNION
  -- through a view: its column's value sources carry on; what decides its rows decides the rows above
  SELECT CASE WHEN h.basis = 'rows' THEN '' ELSE w.column_name END, CASE WHEN h.basis = 'rows' THEN 'rows' ELSE w.basis END,
         h.in_schema, h.in_part, h.in_object, h.in_column, w.hops + 1
  FROM w JOIN h ON (h.schema_name, h.part, h.object_name) = (w.in_schema, w.in_part, w.in_object)
               AND (h.basis = 'rows' OR (h.basis = 'value' AND h.column_name = w.in_column))
  WHERE w.hops < 100)
SELECT w.column_name, w.basis, w.in_schema, w.in_part, w.in_object, w.in_column, min(w.hops) AS hops
FROM w JOIN gloss.object o ON o.live AND o.kind = 'table' AND (o.schema_name, o.part, o.object_name) = (w.in_schema, w.in_part, w.in_object)
GROUP BY ALL
UNION ALL
SELECT column_name, 'not read', schema_name, part, object_name, made_by, NULL FROM h WHERE basis = 'not read';

-- What rests on a column of a table: the columns of views whose value is made from it, through every view between
-- and across schemas (`basis` 'value'); and, with no column name, the views whose rows it decides (`basis` 'rows').
-- A view on the way that could not be read is listed, `basis` 'not read'.
CREATE MACRO gloss.dependent(of, of_table, of_column, of_part := '') AS TABLE
WITH RECURSIVE h AS MATERIALIZED (FROM gloss.hop((
  SELECT list(o.object_id) FROM gloss.reads r JOIN gloss.object o
    ON o.live AND o.kind = 'view' AND (o.schema_name, o.part, o.object_name) = (r.schema_name, r.part, r.object_name)
  WHERE (r.in_schema, r.in_part, r.in_object) = (of, of_part, of_table)))),
w AS (
  SELECT h.schema_name, h.part, h.object_name, h.column_name AS dependent_column, h.basis, 1 AS hops FROM h
  WHERE (h.in_schema, h.in_part, h.in_object, h.in_column) = (of, of_part, of_table, of_column)
  UNION
  -- a view reading a dependent column depends by value or by rows; a view reading a view whose rows depend, by rows
  SELECT h.schema_name, h.part, h.object_name, CASE WHEN w.basis = 'rows' OR h.basis = 'rows' THEN '' ELSE h.column_name END,
         CASE WHEN w.basis = 'rows' OR h.basis = 'rows' THEN 'rows' ELSE 'value' END, w.hops + 1
  FROM w JOIN h ON (h.in_schema, h.in_part, h.in_object) = (w.schema_name, w.part, w.object_name)
               AND (w.basis = 'rows' OR h.in_column = w.dependent_column) AND h.basis <> 'not read'
  WHERE w.hops < 100)
SELECT schema_name, part, object_name, dependent_column AS column_name, basis, min(hops) AS hops FROM w GROUP BY ALL
UNION ALL
SELECT schema_name, part, object_name, column_name, 'not read', NULL FROM h WHERE basis = 'not read';

-- A built-in alarm, computed when read: a view that reads a column a table no longer has (dropped, or renamed), and
-- that was not changed since. From DuckLake's record of columns, the graph and the server's reading of the view:
-- each view over such a table is read with the table's columns as they were, so the column is matched by its table
-- and not by its name alone. No data is read. Only views that read the table directly; the views above them show
-- as broken.
CREATE VIEW gloss.column_gone AS
WITH gone AS MATERIALIZED (
  SELECT o.schema_name, o.part, o.object_name, c.column_name, c.column_type, c.end_snapshot AS snapshot_id,
         (SELECT n.column_name FROM __ducklake_metadata_lake.ducklake_column n
          WHERE n.table_id = c.table_id AND n.column_id = c.column_id AND n.begin_snapshot = c.end_snapshot) AS renamed_to
  FROM __ducklake_metadata_lake.ducklake_column c JOIN gloss.object o ON o.object_id = c.table_id
  WHERE c.end_snapshot IS NOT NULL AND c.parent_column IS NULL AND o.live
    AND NOT EXISTS (FROM __ducklake_metadata_lake.ducklake_column l WHERE l.table_id = c.table_id AND l.end_snapshot IS NULL AND l.column_name = c.column_name)),
-- the views over a table that lost a column, each read with the table's columns as they were
v AS MATERIALIZED (
  SELECT DISTINCT o.object_id, o.schema_name, o.part, o.object_name, o.snapshot_id
  FROM gone g JOIN gloss.edge e ON (e.in_schema, e.in_part, e.in_object) = (g.schema_name, g.part, g.object_name)
  JOIN gloss.object o ON o.live AND o.kind = 'view' AND (o.schema_name, o.part, o.object_name) = (e.schema_name, e.part, e.object_name))
SELECT DISTINCT h.schema_name, h.part, h.object_name, g.schema_name AS in_schema, g.part AS in_part, g.object_name AS in_object,
       g.column_name, g.renamed_to, g.snapshot_id, n.author, n.commit_message AS reason
FROM gone g
JOIN gloss.hop((SELECT list(object_id) FROM v),
               gone := (SELECT coalesce(list({'schema_name': schema_name, 'part': part, 'object_name': object_name, 'column_name': column_name, 'column_type': column_type}), []) FROM gone)) h
  ON (h.in_schema, h.in_part, h.in_object, h.in_column) = (g.schema_name, g.part, g.object_name, g.column_name)
JOIN v ON (v.schema_name, v.part, v.object_name) = (h.schema_name, h.part, h.object_name)
JOIN __ducklake_metadata_lake.ducklake_snapshot_changes n ON n.snapshot_id = g.snapshot_id
WHERE v.snapshot_id < g.snapshot_id;

-- What of the model nobody stated yet. For each output and each table an output reads: what one row is,
-- whether it is a fact or a dimension, the kind of a fact. For the columns of an output, which is what people
-- read: a number without a role (nobody said whether it may be summed), and a measure's unit and how it adds
-- up. A text or a date needs no role to be read rightly, so none is asked for.
-- Nothing is wrong where a row stands here: it is what a reader of the output cannot know yet.
CREATE VIEW gloss.not_stated AS
WITH o AS (SELECT DISTINCT in_schema AS schema_name, in_object AS object_name FROM gloss.reads
           WHERE part = '' AND in_part = '' AND schema_name <> 'gloss'),
f AS (SELECT schema_name, object_name, column_name, property, value->>'$' AS said FROM gloss.object_fact WHERE part = ''),
c AS (SELECT n.schema_name, n.object_name, n.column_name,
             regexp_matches(n.column_type, '^(u?(tiny|small|big|huge)?int|integer|double|float|decimal|real|numeric)') AS number,
             (SELECT any_value(said) FROM f WHERE (f.schema_name, f.object_name, f.column_name, f.property) = (n.schema_name, n.object_name, n.column_name, 'role')) AS role
      FROM gloss.column n JOIN o USING (schema_name, object_name)
      WHERE n.part = '' AND EXISTS (FROM gloss.object v WHERE v.live AND v.kind = 'view' AND (v.schema_name, v.part, v.object_name) = (n.schema_name, '', n.object_name)))
SELECT o.schema_name, o.object_name, '' AS column_name, p.property FROM o, (SELECT unnest(['grain', 'role']) AS property) p
WHERE NOT EXISTS (FROM f WHERE (f.schema_name, f.object_name, f.column_name, f.property) = (o.schema_name, o.object_name, '', p.property))
UNION ALL
SELECT o.schema_name, o.object_name, '', 'fact_type' FROM o
WHERE EXISTS (FROM f WHERE (f.schema_name, f.object_name, f.column_name, f.property, f.said) = (o.schema_name, o.object_name, '', 'role', 'fact'))
  AND NOT EXISTS (FROM f WHERE (f.schema_name, f.object_name, f.column_name, f.property) = (o.schema_name, o.object_name, '', 'fact_type'))
UNION ALL
SELECT schema_name, object_name, column_name, 'role' FROM c WHERE role IS NULL AND number
UNION ALL
SELECT c.schema_name, c.object_name, c.column_name, p.property FROM c, (SELECT unnest(['unit', 'additivity']) AS property) p
WHERE c.role = 'measure'
  AND NOT EXISTS (FROM f WHERE (f.schema_name, f.object_name, f.column_name, f.property) = (c.schema_name, c.object_name, c.column_name, p.property));


-- Reads that take the source or contract they are about: only its own metadata is read.

-- Every stated fact of a source or contract as it stands: on the schema itself (`<schema>._gloss.schema_comment`,
-- the newest row), on its tables and views and on their columns, one row per key, with who and why. `basis` says
-- what a fact rests on. decided: a person stated it, or its comment names a person's decision (`decision`).
-- measured: it is a stated filter, so the row view marks the rows that break it. assumed: an agent stated it and
-- nothing watches it. `problem`: the vocabulary does not know the property (a misspelt name, or one to declare with a
-- row in gloss.vocabulary), or the value is not of a JSON type the vocabulary gives it.
CREATE MACRO gloss.fact(of) AS TABLE
WITH f AS (
  SELECT schema_name, part, object_name, column_name, property, value, snapshot_id, author, reason FROM gloss.object_fact WHERE schema_name = of
  UNION ALL
  SELECT c.schema_name, '', '', '', k.key, k.value, c.snapshot_id, n.author, n.commit_message
  FROM (FROM gloss.rows(of, 'schema_comment') ORDER BY snapshot_id DESC, rowid DESC LIMIT 1) c
  JOIN __ducklake_metadata_lake.ducklake_snapshot_changes n USING (snapshot_id),
       json_each(CASE WHEN c.comment IS NULL THEN '{}' WHEN coalesce(TRY(json_type(c.comment)), '') = 'OBJECT' THEN c.comment ELSE json_object('description', c.comment) END) k)
SELECT f.*, d.value->>'$' AS decision,
       CASE WHEN f.author LIKE 'person:%' OR d.value IS NOT NULL THEN 'decided'
            WHEN ('breaks_' || f.property IN (SELECT function_name FROM duckdb_functions() WHERE schema_name = 'gloss') OR f.property = 'references') AND f.column_name <> '' THEN 'measured'
            ELSE 'assumed' END AS basis,
       CASE WHEN p.name IS NULL THEN 'not in gloss.vocabulary'
            WHEN NOT list_contains(string_split(p.shape, '|'), json_type(f.value)) THEN 'is ' || json_type(f.value) || ', stated as ' || p.shape END AS problem
FROM f
LEFT JOIN f d ON d.property = 'decision' AND (d.part, d.object_name, d.column_name) = (f.part, f.object_name, f.column_name)
LEFT JOIN (SELECT name, arg_max(shape, snapshot_id) AS shape FROM gloss.vocabulary GROUP BY 1) p ON p.name = f.property;

-- The newest outcome of each thing the server did for a source or contract that the lake does not show by itself:
-- a load, a row view. A row view the engine refused has no later outcome of its own: its failure ends when the view
-- was written after it, or when what it watches is gone. The lake shows both.
CREATE MACRO gloss.result_now(of) AS TABLE
SELECT r.* FROM (
  SELECT schema_name, kind, part, object_name, column_name, measure,
         arg_max_null(value, built_snapshot_id) AS value, arg_max_null(error, built_snapshot_id) AS error, max(built_snapshot_id) AS built_snapshot_id
  FROM gloss.rows(of, 'result') GROUP BY ALL) r
WHERE NOT (r.kind = 'filters' AND (
  EXISTS (FROM gloss.object v WHERE v.live AND v.snapshot_id > r.built_snapshot_id
          AND (v.schema_name, v.part, v.object_name) = (r.schema_name, r.part, r.object_name))
  OR NOT EXISTS (FROM gloss.object w WHERE w.live AND (w.schema_name, w.part, w.object_name || '_checked') = (r.schema_name, '', r.object_name))));

-- The questions of a source or contract nobody has decided yet: every column of its row, with who asked and when,
-- and what was said on it since without deciding it.
CREATE MACRO gloss.question_open(of) AS TABLE
SELECT q.schema_name, q.question_id, q.subjects, q.question, q.evidence, q.form, q.proposal, n.author AS asked_by, q.snapshot_id,
       (SELECT list({'by': m.author, 'remark': r.remark} ORDER BY r.snapshot_id, r.rowid)
        FROM gloss.rows(of, 'remark') r JOIN __ducklake_metadata_lake.ducklake_snapshot_changes m ON m.snapshot_id = r.snapshot_id
        WHERE r.question_id = q.question_id) AS remarks
FROM gloss.rows(of, 'question') q JOIN __ducklake_metadata_lake.ducklake_snapshot_changes n ON n.snapshot_id = q.snapshot_id
WHERE NOT EXISTS (FROM gloss.rows(of, 'decision') d WHERE d.question_id = q.question_id)
ORDER BY q.snapshot_id, q.rowid;

-- A contract as it stands, its facts side by side. Nothing is rolled into one figure: that is the owner's to say.
CREATE MACRO gloss.contract_state(of) AS TABLE
SELECT of AS schema_name,
       count(*) FILTER (basis = 'decided') AS terms_decided, count(*) FILTER (basis = 'measured') AS terms_measured,
       count(*) FILTER (basis = 'assumed') AS terms_assumed,
       (SELECT count(*) FROM gloss.check_state c WHERE c.schema_name = of) AS checks,
       (SELECT count(*) FROM gloss.question_open(of)) AS questions_open
FROM gloss.fact(of) WHERE part = '' AND property NOT IN ('decision', 'reason');

-- The snapshot that last changed what a name stands for: a table's rows, shape or comment, a view's query, the
-- name coming or going. `caller_snapshot_id` leaves out what the server's runs wrote. Of the lake's snapshots only
-- those after `since` are read for changes of rows: whoever asks knows that all was up to date then. The metadata
-- in `_gloss` is not among the names: what of it makes a run due is read in the pass (after/unit.sql).
CREATE MACRO gloss.last_change(since := -1) AS TABLE
WITH who AS (SELECT snapshot_id, author FROM __ducklake_metadata_lake.ducklake_snapshot_changes),
named AS (
  SELECT schema_id, table_name AS object_name, 'table' AS kind, table_id AS id, begin_snapshot, end_snapshot FROM __ducklake_metadata_lake.ducklake_table
  UNION ALL SELECT schema_id, view_name, 'view', view_id, begin_snapshot, end_snapshot FROM __ducklake_metadata_lake.ducklake_view),
touched AS (
  SELECT unnest(e.value)::BIGINT AS id, max(snapshot_id) AS snapshot_id, max(snapshot_id) FILTER (author IS DISTINCT FROM 'server') AS caller_snapshot_id
  FROM (SELECT snapshot_id, author, unnest(map_entries(changes)) AS e FROM lake.snapshots() WHERE snapshot_id > since)
  WHERE e.key IN ('tables_inserted_into', 'tables_deleted_from', 'tables_altered', 'inlined_insert', 'inlined_delete', 'views_altered') GROUP BY 1)
SELECT p.schema_name, p.part, n.object_name, arg_max(n.kind, n.begin_snapshot) AS kind, bool_or(n.end_snapshot IS NULL) AS live,
       max(greatest(n.begin_snapshot, coalesce(n.end_snapshot, 0), CASE WHEN n.end_snapshot IS NULL THEN coalesce(t.snapshot_id, 0) ELSE 0 END)) AS snapshot_id,
       max(greatest(CASE WHEN b.author IS DISTINCT FROM 'server' THEN n.begin_snapshot ELSE 0 END,
                    CASE WHEN n.end_snapshot IS NOT NULL AND e.author IS DISTINCT FROM 'server' THEN n.end_snapshot ELSE 0 END,
                    CASE WHEN n.end_snapshot IS NULL THEN coalesce(t.caller_snapshot_id, 0) ELSE 0 END)) AS caller_snapshot_id
FROM named n JOIN gloss.schema_path p USING (schema_id) LEFT JOIN touched t USING (id)
LEFT JOIN who b ON b.snapshot_id = n.begin_snapshot LEFT JOIN who e ON e.snapshot_id = n.end_snapshot
WHERE p.schema_name <> 'gloss' AND p.part <> '_gloss' GROUP BY p.schema_name, p.part, n.object_name;

-- A contract as a document of the Open Data Contract Standard 3.2. Draft while a term is not decided.
CREATE MACRO gloss.odcs(of) AS TABLE
WITH said AS (
  SELECT schema_name, object_name, column_name, json_group_object(property, value) AS s, bool_or(basis <> 'decided') AS open
  FROM gloss.fact(of) WHERE part = '' AND property NOT IN ('decision', 'reason') GROUP BY ALL),
typed AS (
  SELECT *, CASE WHEN column_type LIKE '%[]' THEN 'array' WHEN column_type LIKE 'struct%' THEN 'object' WHEN column_type LIKE 'map%' THEN 'map'
                 WHEN column_type LIKE 'bool%' THEN 'boolean' WHEN column_type LIKE 'timestamp%' THEN 'timestamp'
                 WHEN column_type LIKE 'date%' THEN 'date' WHEN column_type LIKE 'time%' THEN 'time'
                 WHEN regexp_matches(column_type, '^(u?(tiny|small|big|huge)?int|integer)') THEN 'integer'
                 WHEN regexp_matches(column_type, '^(double|float|decimal|real|numeric)') THEN 'number' ELSE 'string' END AS logical
  FROM gloss.column WHERE schema_name = of),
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
         ORDER BY c.column_order) AS properties, coalesce(bool_or(s.open), false) AS open,
         (SELECT any_value(o.kind) FROM gloss.object o WHERE o.live AND (o.schema_name, o.part, o.object_name) = (c.schema_name, '', c.object_name)) AS kind
  FROM typed c LEFT JOIN said s USING (schema_name, object_name, column_name)
  LEFT JOIN said t ON (t.schema_name, t.object_name, t.column_name) = (c.schema_name, c.object_name, '')
  WHERE c.part = '' GROUP BY ALL),
tbl AS (
  SELECT col.schema_name, list(json_merge_patch('{}', json_object('name', col.object_name, 'physicalType', col.kind, 'logicalType', 'object',
           'dataGranularityDescription', t.s->>'grain', 'properties', col.properties,
           'quality', (SELECT json_group_array(json_merge_patch('{}', json_object('type', 'sql', 'description', k.rule, 'severity', k.severity, 'dimension', k.dimension, 'query', k.sql, 'mustBe', 0)))
                       FROM gloss.check_state k WHERE k.schema_name = col.schema_name AND EXISTS (FROM gloss.reads r
                         WHERE (r.schema_name, r.part, r.object_name, r.in_schema, r.in_part, r.in_object) = (k.schema_name, k.part, k.object_name, col.schema_name, '', col.object_name))))) ORDER BY col.object_name) AS schema,
         bool_or(col.open OR coalesce(t.open, true)) AS open
  FROM col LEFT JOIN said t ON (t.schema_name, t.object_name, t.column_name) = (col.schema_name, col.object_name, '') GROUP BY ALL)
SELECT c.schema_name, json_merge_patch('{}', json_object(
         'apiVersion', 'v3.2.0', 'kind', 'DataContract', 'id', c.schema_name, 'name', c.schema_name, 'version', '1.0.0',
         'status', CASE WHEN c.open OR tbl.open THEN 'draft' ELSE 'active' END,
         'description', json_object('purpose', c.s->>'purpose', 'usage', c.s->>'usage', 'limitations', c.s->>'limitations'),
         'team', json_object('members', json_array(json_object('username', c.s->>'owner', 'role', 'owner'))),
         'slaProperties', c.s->'sla', 'schema', tbl.schema)) AS document
FROM said c LEFT JOIN tbl USING (schema_name) WHERE c.object_name = '';
