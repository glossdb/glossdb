-- Names, and DuckLake's own record (__ducklake_metadata_lake) of schemas, tables and views. Nothing here is stored.
-- `gloss` holds what an agent or a person calls. `gloss._lib` holds what our own statements and the row views call.
CREATE SCHEMA gloss._lib;
CREATE MACRO gloss._lib.ident(x) AS '"' || replace(x, '"', '""') || '"';
-- A name of two parts as one text, a part quoted where it holds a dot or a quote.
CREATE MACRO gloss._lib.name(s, o) AS concat_ws('.', CASE WHEN regexp_full_match(s, '[^."]+') THEN s ELSE gloss._lib.ident(s) END,
                                                      CASE WHEN regexp_full_match(o, '[^."]+') THEN o ELSE gloss._lib.ident(o) END);
CREATE MACRO gloss._lib.sql_name(s, p, o) AS
  concat_ws('.', gloss._lib.ident(s), CASE WHEN p <> '' THEN gloss._lib.ident(p) END, gloss._lib.ident(o));
CREATE MACRO gloss._lib.lit(x) AS '''' || replace(x, '''', '''''') || '''';

-- Every schema of the lake by its parts: the top-level schema (a source or a contract) and the part (_build,
-- _checks, _gloss, or ''). The engine's catalogs name a part without its schema; DuckLake's record has the parent, also
-- of a schema that is gone (`gloss._lib.schemas`).
CREATE VIEW gloss._lib.schemas AS
SELECT s.schema_id, coalesce(p.schema_name, s.schema_name) AS schema_name, CASE WHEN p.schema_id IS NULL THEN '' ELSE s.schema_name END AS part, s.begin_snapshot, s.end_snapshot
FROM __ducklake_metadata_lake.ducklake_schema s LEFT JOIN __ducklake_metadata_lake.ducklake_schema p ON p.schema_id = s.parent_schema_id;

-- The server's model (gloss_model) is a cache of what the server derives from the definitions of the lake, and it
-- stands at one snapshot (gloss_model.at). A write commits to the lake first and updates the model after. A read
-- between the two does not wait. A reading call takes the snapshot the model stands at once, when it starts, into
-- the variable `read_at` of its connection (crates/core/src/lib.rs, `reading`). The server's views read the schemas,
-- the objects, their columns and the comments as they were at that snapshot, so that the catalog and the model are
-- of one snapshot. A snapshot that changes only rows changes none of these records, so the model does not move
-- with it. Without the variable, in a write and in the server's own work, the records are the current ones.
-- Whether a record of DuckLake that began at snapshot `began` is there for the read, and whether one from `began`
-- until `ended` is the one the read takes.
CREATE MACRO gloss._lib.began(began) AS getvariable('read_at') IS NULL OR began <= getvariable('read_at');
CREATE MACRO gloss._lib.as_of(began, ended) AS gloss._lib.began(began) AND (ended IS NULL OR ended > getvariable('read_at'));
-- The snapshot such a read is of: the newest one that has the definitions the model stands at. A check is asked for at
-- this snapshot, so that its result is of the definitions the read lists.
CREATE VIEW gloss._lib.snapshot AS
SELECT max(s.snapshot_id) AS id FROM __ducklake_metadata_lake.ducklake_snapshot s JOIN gloss_model.at m USING (schema_version);
CREATE VIEW gloss.schemas AS SELECT * EXCLUDE (begin_snapshot, end_snapshot) FROM gloss._lib.schemas WHERE gloss._lib.as_of(begin_snapshot, end_snapshot);

-- Every record DuckLake has of a table, a view or a macro: its name from `begin_snapshot` until `end_snapshot`, also
-- where its schema is gone (`schema_id` not in gloss.schemas). A replaced one has a new id; a renamed one has a new
-- record under its id. `thing`: what a text means by the name. The engine has one name space for tables and views, one
-- for table macros and one for scalar macros, and finds a name in any case.
CREATE MACRO gloss._lib.thing(s, p, o, k) AS
  {'schema_name': lower(s), 'part': lower(p), 'object_name': lower(o), 'kind': CASE WHEN k LIKE '% macro' THEN k ELSE 'table or view' END};
CREATE MACRO gloss._lib.scan(n) AS gloss._lib.thing(n[1], IF(len(n) = 3, n[2], ''), n[-1], 'table');
CREATE VIEW gloss._lib.named AS
SELECT o.object_id, o.kind, o.schema_id, p.schema_name, p.part, o.object_name, gloss._lib.thing(p.schema_name, p.part, o.object_name, o.kind) AS thing, o.begin_snapshot, o.end_snapshot
FROM (SELECT table_id AS object_id, 'table' AS kind, schema_id, table_name AS object_name, begin_snapshot, end_snapshot FROM __ducklake_metadata_lake.ducklake_table
      UNION ALL
      SELECT view_id, 'view', schema_id, view_name, begin_snapshot, end_snapshot FROM __ducklake_metadata_lake.ducklake_view
      UNION ALL
      SELECT macro_id, i.type || ' macro', schema_id, macro_name, begin_snapshot, end_snapshot
      FROM __ducklake_metadata_lake.ducklake_macro JOIN __ducklake_metadata_lake.ducklake_macro_impl i USING (macro_id) WHERE i.impl_id = 0) o
JOIN gloss._lib.schemas p USING (schema_id);

-- Every table, view and macro of the lake. `snapshot_id`: the snapshot that created it, replaced it or renamed it; not
-- a change of its rows.
CREATE VIEW gloss._lib.here AS SELECT * EXCLUDE (begin_snapshot, end_snapshot), begin_snapshot AS snapshot_id FROM gloss._lib.named WHERE gloss._lib.as_of(begin_snapshot, end_snapshot);
CREATE VIEW gloss.objects AS SELECT object_id, kind, schema_name, part, object_name, snapshot_id FROM gloss._lib.here ORDER BY schema_name, part, object_name, kind;
-- The tables and views among them: what has rows and columns. A macro may have the full name of one.
CREATE VIEW gloss._lib.tables AS FROM gloss._lib.here WHERE kind IN ('table', 'view');

-- Their columns with types, in order. A table's are DuckLake's record; a view's are the engine's, kept in memory
-- by the server (gloss_model.column) since the view or something it reads was last defined. A view the engine no
-- longer accepts has none.
CREATE VIEW gloss.columns AS
SELECT o.schema_name, o.part, o.object_name, c.column_name, c.column_order, c.column_type, o.kind
FROM __ducklake_metadata_lake.ducklake_column c JOIN gloss.objects o ON o.object_id = c.table_id AND o.kind = 'table'
WHERE gloss._lib.as_of(c.begin_snapshot, c.end_snapshot) AND c.parent_column IS NULL
UNION ALL
SELECT o.schema_name, o.part, o.object_name, c.column_name, c.column_order, c.column_type, o.kind
FROM gloss_model.column c JOIN gloss._lib.here o USING (thing)
ORDER BY schema_name, part, object_name, column_order;

-- Edges go from dependent to input. The model reconciles parsed names and bound scans in one transaction.
-- A table reads through its producer only along a separate 'filled by' edge.

-- The full names in a query, as the engine's parser reads it. A first part before a schema is a schema with a part
-- (`<schema>._build.<view>`). A table without a schema is a name inside the query or a file, and a function without one is
-- the engine's: the door takes no view or macro that names something of the lake so.
CREATE MACRO gloss._lib.names(query) AS TABLE
SELECT DISTINCT gloss._lib.thing(CASE WHEN c IN ('', 'lake') THEN s ELSE c END, CASE WHEN c IN ('', 'lake') THEN '' ELSE s END, n, k) AS thing
FROM (SELECT coalesce(value->>'catalog_name', value->>'catalog', '') AS c, coalesce(value->>'schema_name', value->>'schema', '') AS s,
             coalesce(value->>'table_name', value->>'function_name') AS n,
             CASE WHEN value->>'type' = 'BASE_TABLE' THEN 'table' WHEN key = 'function' THEN 'table macro' ELSE 'scalar macro' END AS k
      FROM json_tree(json_serialize_sql(query)::JSON) WHERE type = 'OBJECT' AND (value->>'type' = 'BASE_TABLE' OR value->>'class' = 'FUNCTION'))
WHERE s <> '';

-- What a query, as the engine's parser has it, can read. 'lake': it names a table with its schema, or calls a function that
-- is not the engine's or one that takes a table's name as a string. 'local': the tables it names have no schema (a
-- file, a CTE). NULL: it names no table.
CREATE MACRO gloss._lib.inputs(tree) AS (
  SELECT CASE
    WHEN bool_or((value->>'type' = 'BASE_TABLE' AND coalesce(value->>'schema_name', '') <> '')
              OR (value->>'class' = 'FUNCTION' AND (lower(value->>'function_name') NOT IN (FROM gloss_model.function)
                  OR lower(value->>'function_name') IN ('query', 'query_table')))) THEN 'lake'
    WHEN bool_or(value->>'type' = 'BASE_TABLE') THEN 'local' END
  FROM json_tree(tree) WHERE type = 'OBJECT');

-- Both the contract facts and the producer mapping use this history. A comment follows a
-- rename by id and survives a replacement under the same name.
CREATE VIEW gloss._lib.object_comments AS
SELECT n.thing, t.begin_snapshot AS snapshot_id, t.value AS comment
FROM __ducklake_metadata_lake.ducklake_tag t
JOIN (SELECT object_id, arg_max(thing, begin_snapshot) AS thing FROM gloss._lib.named
      WHERE schema_id IN (SELECT schema_id FROM gloss.schemas) GROUP BY 1) n USING (object_id)
WHERE t.key = 'comment' AND gloss._lib.began(t.begin_snapshot);

-- The table a comment asks for: `["<schema>", "<table>"]`, or with a part between them.
CREATE MACRO gloss._lib.asked(stated) AS
  CASE WHEN json_type(stated) = 'ARRAY' AND json_array_length(stated) IN (2, 3)
       THEN {'schema_name': stated->>0, 'part': CASE json_array_length(stated) WHEN 3 THEN stated->>1 ELSE '' END, 'object_name': stated->>-1} END;

-- What a change reaches. `changed`: things, each with whether its rows and whether its definition changed. Along `reads`
-- always, and along `filled by` where rows changed and `fills` says that the tables are still to be filled.
CREATE MACRO gloss._lib.reached(changed, fills) AS TABLE
WITH RECURSIVE r(thing, by_rows, by_definition) AS (
  SELECT c.thing, c.by_rows, c.by_definition FROM (SELECT unnest(changed) AS c)
  UNION
  SELECT e.thing, r.by_rows, r.by_definition AND e.relationship = 'reads'
  FROM r JOIN gloss_model.edge e ON e.needs = r.thing AND (e.relationship = 'reads' OR (fills AND r.by_rows)))
SELECT thing, bool_or(by_rows) AS by_rows, bool_or(by_definition) AS by_definition FROM r GROUP BY thing;

-- The things a graph read is asked for by a name, of every kind that has it or of the one named, whether there or only
-- named somewhere. A name nothing has, or a column a table or view does not have, is an error with the name, so
-- that no row is never read as "nothing depends on it".
CREATE MACRO gloss._lib.asked_for(of, of_part, of_object, of_kind := NULL, of_column := NULL) AS TABLE
WITH t AS (SELECT DISTINCT thing FROM (SELECT thing FROM gloss._lib.here UNION ALL SELECT needs FROM gloss_model.edge)
           WHERE thing IN (SELECT gloss._lib.thing(of, of_part, of_object, unnest(CASE WHEN of_kind IS NULL THEN ['table', 'table macro', 'scalar macro'] ELSE [of_kind] END))))
SELECT thing FROM t
UNION ALL
SELECT error('The ' || CASE of_kind WHEN 'table' THEN 'table or view' ELSE coalesce(of_kind, 'table, view or macro') END || ' ' || concat_ws('.', of, nullif(of_part, ''), of_object) || ' does not exist in the lake') WHERE NOT EXISTS (FROM t)
UNION ALL
SELECT error(concat_ws('.', of, nullif(of_part, ''), of_object) || ' has no column ' || of_column)
WHERE of_column IS NOT NULL AND NOT EXISTS (FROM gloss.columns WHERE (schema_name, part, object_name, column_name) = (of, of_part, of_object, of_column));

-- Shared shortest paths. Keep the root when scheduling several producers together. Only the
-- public reads join back to the catalog for the spelling and the kind of each live object.
CREATE MACRO gloss._lib.walk(roots, downstream) AS TABLE
WITH RECURSIVE arcs AS MATERIALIZED (
  SELECT IF(downstream, needs, thing) AS src, IF(downstream, thing, needs) AS dst
  FROM gloss_model.edge),
paths(root, thing, distance) USING KEY (root, thing) AS (
  SELECT DISTINCT src, dst, 1 FROM arcs WHERE src IN (SELECT unnest(roots))
  UNION
  SELECT p.root, a.dst, min(p.distance) + 1 FROM paths p JOIN arcs a ON a.src = p.thing
  ANTI JOIN recurring.paths seen ON (seen.root, seen.thing) = (p.root, a.dst) GROUP BY p.root, a.dst)
FROM paths;

-- Start in every namespace that matches the name. A missing input retains its name and has no kind.
CREATE MACRO gloss._lib.related(s, p, n, k, down) AS TABLE
WITH starts AS (FROM gloss._lib.asked_for(s, p, n, of_kind := k)),
d AS (SELECT thing, min(distance) AS distance FROM gloss._lib.walk((SELECT list(thing) FROM starts), down) GROUP BY thing)
SELECT coalesce(o.schema_name, d.thing.schema_name) AS schema_name, coalesce(o.part, d.thing.part) AS part,
       coalesce(o.object_name, d.thing.object_name) AS object_name, o.kind, d.distance
FROM d LEFT JOIN gloss._lib.here o USING (thing);

CREATE MACRO gloss.downstream(of, of_object, of_part := '', of_kind := NULL) AS TABLE
FROM gloss._lib.related(of, of_part, of_object, of_kind, true);
CREATE MACRO gloss.upstream(of, of_object, of_part := '', of_kind := NULL) AS TABLE
FROM gloss._lib.related(of, of_part, of_object, of_kind, false);

-- The rows of one table of a schema's metadata (`<schema>._gloss.<table>`) as they stand, each with the snapshot
-- that wrote it and its place among the rows written. The schema is named first, and only its table is read.
CREATE MACRO gloss._lib.rows(of, t) AS TABLE
SELECT of AS schema_name, * FROM query('SELECT snapshot_id, rowid, * FROM lake.' || gloss._lib.sql_name(of, '_gloss', t));
