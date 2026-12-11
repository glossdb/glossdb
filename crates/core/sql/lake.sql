-- Names, and DuckLake's own record (__ducklake_metadata_lake) of schemas, tables and views. Nothing here is stored.
-- `gloss` holds what an agent or a person calls. `gloss._lib` holds what our own statements and the row views call.
CREATE SCHEMA gloss._lib;
CREATE MACRO gloss._lib.ident(x) AS '"' || replace(x, '"', '""') || '"';
-- A name of two parts as one text, a part quoted where it holds a dot or a quote; and the parts of such a text.
CREATE MACRO gloss._lib.name(s, o) AS concat_ws('.', CASE WHEN regexp_full_match(s, '[^."]+') THEN s ELSE gloss._lib.ident(s) END,
                                                      CASE WHEN regexp_full_match(o, '[^."]+') THEN o ELSE gloss._lib.ident(o) END);
CREATE MACRO gloss._lib.name_parts(t) AS list_transform(regexp_extract_all(t, '"(?:[^"]|"")*"|[^."]+'),
                                                        lambda p: CASE WHEN p[1] = '"' THEN replace(p[2:-2], '""', '"') ELSE p END);
CREATE MACRO gloss._lib.sql_name(s, p, o) AS
  concat_ws('.', gloss._lib.ident(s), CASE WHEN p <> '' THEN gloss._lib.ident(p) END, gloss._lib.ident(o));
CREATE MACRO gloss._lib.lit(x) AS '''' || replace(x, '''', '''''') || '''';

-- Every schema of the lake by its parts: the top-level schema (a source or a contract) and the part (_build,
-- _checks, _gloss, or ''). The engine's catalogs name a part without its schema; DuckLake's record has the parent.
CREATE VIEW gloss.schemas AS
SELECT s.schema_id, coalesce(p.schema_name, s.schema_name) AS schema_name, CASE WHEN p.schema_id IS NULL THEN '' ELSE s.schema_name END AS part
FROM __ducklake_metadata_lake.ducklake_schema s
LEFT JOIN __ducklake_metadata_lake.ducklake_schema p ON p.schema_id = s.parent_schema_id AND p.end_snapshot IS NULL
WHERE s.end_snapshot IS NULL;

-- Every record DuckLake has of a table or view in a schema that exists: its name from `begin_snapshot` until
-- `end_snapshot`. A replaced view has a new id; a renamed one has a new record under its id.
CREATE VIEW gloss._lib.named AS
SELECT o.object_id, o.kind, p.schema_name, p.part, o.object_name, o.begin_snapshot, o.end_snapshot
FROM (SELECT table_id AS object_id, 'table' AS kind, schema_id, table_name AS object_name, begin_snapshot, end_snapshot FROM __ducklake_metadata_lake.ducklake_table
      UNION ALL
      SELECT view_id, 'view', schema_id, view_name, begin_snapshot, end_snapshot FROM __ducklake_metadata_lake.ducklake_view) o
JOIN gloss.schemas p USING (schema_id);

-- Every table and view of the lake. `snapshot_id`: the snapshot that created it, replaced it or renamed it; not a
-- change of its rows.
CREATE VIEW gloss.objects AS
SELECT object_id, kind, schema_name, part, object_name, begin_snapshot AS snapshot_id FROM gloss._lib.named WHERE end_snapshot IS NULL;

-- Their columns with types, in order. A table's are DuckLake's record; a view's are the engine's, kept in memory
-- by the server (gloss_model.column) since the view or something it reads was last defined. A view the engine no
-- longer accepts has none.
CREATE VIEW gloss.columns AS
SELECT o.schema_name, o.part, o.object_name, c.column_name, c.column_order, c.column_type, o.kind
FROM __ducklake_metadata_lake.ducklake_column c JOIN gloss.objects o ON o.object_id = c.table_id AND o.kind = 'table'
WHERE c.end_snapshot IS NULL AND c.parent_column IS NULL
UNION ALL
SELECT o.schema_name, o.part, o.object_name, c.column_name, c.column_order, c.column_type, o.kind
FROM gloss_model.column c JOIN gloss.objects o ON o.object_id = c.view_id AND o.kind = 'view';

-- Who reads whom, one step: per view, each name its text reads, by its place in the lake. A name without a schema
-- is in the view's own; a first part that is no catalog is a schema with a part (`<schema>._build.<view>`). A name
-- that is no table or view of the lake is a name inside the query; who joins the objects leaves it out.
-- The engine finds a name in any case, so a name is given as the catalog spells it where the lake has it.
CREATE VIEW gloss._lib.edge AS
WITH named AS (
  SELECT e.view_id, CASE WHEN e.c NOT IN ('', 'lake') THEN e.c WHEN e.s <> '' THEN e.s ELSE o.schema_name END AS s,
         CASE WHEN e.c NOT IN ('', 'lake') THEN e.s WHEN e.s <> '' THEN '' ELSE o.part END AS p, e.n
  FROM gloss_model.edge e JOIN gloss.objects o ON o.object_id = e.view_id)
SELECT n.view_id, coalesce(t.schema_name, n.s) AS in_schema, coalesce(t.part, n.p) AS in_part, coalesce(t.object_name, n.n) AS in_object
FROM named n LEFT JOIN gloss.objects t ON (lower(t.schema_name), lower(t.part), lower(t.object_name)) = (lower(n.s), lower(n.p), lower(n.n));

-- Whether the lake has the table or view a graph read was asked for, and the column where one is named: a name it
-- does not have is the engine's error with the name, so that no row is never read as "nothing depends on it".
CREATE MACRO gloss._lib.there(of, of_part, of_object, of_column := NULL) AS
  CASE WHEN NOT EXISTS (FROM gloss.objects WHERE (schema_name, part, object_name) = (of, of_part, of_object))
       THEN error('the lake has no table or view ' || concat_ws('.', of, nullif(of_part, ''), of_object))
       WHEN of_column IS NOT NULL AND NOT EXISTS (FROM gloss.columns WHERE (schema_name, part, object_name, column_name) = (of, of_part, of_object, of_column))
       THEN error(concat_ws('.', of, nullif(of_part, ''), of_object) || ' has no column ' || of_column)
       ELSE true END;

-- Everything a table or view is read by, through every view between, with the shortest distance (1: it is named
-- in the view's text). For something in a part: gloss.downstream('<schema>', '<name>', of_part := '_build').
CREATE MACRO gloss.downstream(of, of_object, of_part := '') AS TABLE
WITH RECURSIVE d AS (
  SELECT e.view_id AS object_id, 1 AS distance FROM gloss._lib.edge e WHERE (e.in_schema, e.in_part, e.in_object) = (of, of_part, of_object)
  UNION
  SELECT e.view_id, d.distance + 1 FROM d JOIN gloss.objects o USING (object_id)
  JOIN gloss._lib.edge e ON (e.in_schema, e.in_part, e.in_object) = (o.schema_name, o.part, o.object_name))
SELECT o.schema_name, o.part, o.object_name, o.kind, min(d.distance) AS distance, o.object_id
FROM d JOIN gloss.objects o USING (object_id) GROUP BY ALL
UNION ALL SELECT NULL, NULL, NULL, NULL, NULL, NULL WHERE NOT gloss._lib.there(of, of_part, of_object);

-- Everything a view reads, through every view between, down to the tables, with the shortest distance.
CREATE MACRO gloss.upstream(of, of_object, of_part := '') AS TABLE
WITH RECURSIVE u AS (
  SELECT t.object_id, 1 AS distance FROM gloss.objects o JOIN gloss._lib.edge e ON e.view_id = o.object_id
  JOIN gloss.objects t ON (t.schema_name, t.part, t.object_name) = (e.in_schema, e.in_part, e.in_object)
  WHERE (o.schema_name, o.part, o.object_name) = (of, of_part, of_object)
  UNION
  SELECT t.object_id, u.distance + 1 FROM u JOIN gloss._lib.edge e ON e.view_id = u.object_id
  JOIN gloss.objects t ON (t.schema_name, t.part, t.object_name) = (e.in_schema, e.in_part, e.in_object))
SELECT o.schema_name, o.part, o.object_name, o.kind, min(u.distance) AS distance, o.object_id
FROM u JOIN gloss.objects o USING (object_id) GROUP BY ALL
UNION ALL SELECT NULL, NULL, NULL, NULL, NULL, NULL WHERE NOT gloss._lib.there(of, of_part, of_object);

-- The rows of one table of a schema's metadata (`<schema>._gloss.<table>`) as they stand, each with the snapshot
-- that wrote it and its place among the rows written: the same rows as `SELECT snapshot_id, rowid, * FROM
-- <schema>._gloss.<table>`, read through DuckLake's change feed because that takes the table's name as a value.
-- Of each row the last change counts: a deleted row is not among them. The schema is named first, and only its
-- table is read.
CREATE MACRO gloss._lib.rows(of, t) AS TABLE
SELECT of AS schema_name, * EXCLUDE (change_type) FROM (
  FROM ducklake_table_changes('lake', gloss._lib.ident(of) || '._gloss', t, TIMESTAMPTZ '1970-01-01', now())
  QUALIFY row_number() OVER (PARTITION BY rowid ORDER BY snapshot_id DESC, change_type = 'update_preimage') = 1)
WHERE change_type IN ('insert', 'update_postimage');
