-- Names, and DuckLake's own record (__ducklake_metadata_lake) of schemas, tables and views. Nothing here is stored.
CREATE MACRO gloss.ident(x) AS '"' || replace(x, '"', '""') || '"';
-- A name of two parts as one text, a part quoted where it holds a dot or a quote; and the parts of such a text.
CREATE MACRO gloss.name(s, o) AS concat_ws('.', CASE WHEN regexp_full_match(s, '[^."]+') THEN s ELSE gloss.ident(s) END,
                                                 CASE WHEN regexp_full_match(o, '[^."]+') THEN o ELSE gloss.ident(o) END);
CREATE MACRO gloss.name_parts(t) AS list_transform(regexp_extract_all(t, '"(?:[^"]|"")*"|[^."]+'),
                                                   lambda p: CASE WHEN p[1] = '"' THEN replace(p[2:-2], '""', '"') ELSE p END);
CREATE MACRO gloss.sql_name(s, p, o) AS
  concat_ws('.', gloss.ident(s), CASE WHEN p <> '' THEN gloss.ident(p) END, gloss.ident(o));

CREATE MACRO gloss.lit(x) AS '''' || replace(x, '''', '''''') || '''';

-- A schema by its parts: the top-level schema (a source or a contract) and the part (_build, _checks, _gloss, or '').
-- Every schema the lake ever held; `live` while it exists. The engine's catalogs name a part without its schema.
CREATE VIEW gloss.schema_path AS
WITH s AS (SELECT schema_id, arg_max(schema_name, begin_snapshot) AS name, arg_max(parent_schema_id, begin_snapshot) AS parent,
                  bool_or(end_snapshot IS NULL) AS live
           FROM __ducklake_metadata_lake.ducklake_schema GROUP BY 1)
SELECT s.schema_id, coalesce(p.name, s.name) AS schema_name, CASE WHEN p.name IS NULL THEN '' ELSE s.name END AS part, s.live
FROM s LEFT JOIN s p ON p.schema_id = s.parent;

-- Every table and view the lake ever held, under its newest name; `live` while it exists. `snapshot_id`: the
-- snapshot that created it or last redefined it, not a change of its rows.
CREATE VIEW gloss.object AS
SELECT o.id AS object_id, o.kind, p.schema_name, p.part, o.object_name, o.changed AS snapshot_id, o.live
FROM (SELECT table_id AS id, 'table' AS kind, arg_max(schema_id, begin_snapshot) AS schema_id,
             arg_max(table_name, begin_snapshot) AS object_name, max(begin_snapshot) AS changed, bool_or(end_snapshot IS NULL) AS live
      FROM __ducklake_metadata_lake.ducklake_table GROUP BY 1
      UNION ALL
      SELECT view_id, 'view', arg_max(schema_id, begin_snapshot), arg_max(view_name, begin_snapshot), max(begin_snapshot), bool_or(end_snapshot IS NULL)
      FROM __ducklake_metadata_lake.ducklake_view GROUP BY 1) o
JOIN gloss.schema_path p USING (schema_id);

-- The rows of one table of a schema's metadata (`<schema>._gloss.<table>`) as they stand, each with the snapshot
-- that wrote it and its place among the rows written: the same rows as `SELECT snapshot_id, rowid, * FROM
-- <schema>._gloss.<table>`, read through DuckLake's change feed because that takes the table's name as a value.
-- Of each row the last change counts: a deleted row is not among them. The schema is named first, and only its
-- table is read.
CREATE MACRO gloss.rows(of, t) AS TABLE
SELECT of AS schema_name, * EXCLUDE (change_type) FROM (
  FROM ducklake_table_changes('lake', gloss.ident(of) || '._gloss', t, TIMESTAMPTZ '1970-01-01', now())
  QUALIFY row_number() OVER (PARTITION BY rowid ORDER BY snapshot_id DESC, change_type = 'update_preimage') = 1)
WHERE change_type IN ('insert', 'update_postimage');
