-- Brings the model up to the lake, from the snapshot `model_at` it stands at to `model_to`.
-- What was defined since: what came or went, and the tables whose columns did.
SET VARIABLE model_defined = (SELECT coalesce(list(DISTINCT thing), []) FROM (
  SELECT thing FROM gloss._lib.named WHERE begin_snapshot > getvariable('model_at') OR end_snapshot > getvariable('model_at')
  UNION ALL
  SELECT o.thing FROM __ducklake_metadata_lake.ducklake_column c JOIN gloss._lib.here o ON o.object_id = c.table_id
  WHERE c.begin_snapshot > getvariable('model_at') OR c.end_snapshot > getvariable('model_at')));
-- The engine looks a name without its schema up each time, so something that came or went can change what others of that
-- name mean: what reads one of that name is read again.
SET VARIABLE model_defined = (SELECT list_distinct(getvariable('model_defined') || coalesce(list(thing), [])) FROM gloss_model.edge
  WHERE relationship = 'reads' AND (needs.object_name, needs.kind) IN (SELECT (d.object_name, d.kind) FROM (SELECT unnest(getvariable('model_defined')) AS d)));
-- Who reads whom: the texts of the views and macros among it, a macro's in each of its forms. The server's own are not
-- read, and its macros are no part of the graph, like the engine's functions.
DELETE FROM gloss_model.edge WHERE relationship = 'filled by' OR thing IN (SELECT unnest(getvariable('model_defined')));
INSERT INTO gloss_model.edge
WITH t AS MATERIALIZED (
  SELECT * FROM (SELECT o.thing, v.sql FROM gloss._lib.here o JOIN __ducklake_metadata_lake.ducklake_view v ON v.view_id = o.object_id AND v.end_snapshot IS NULL
                 UNION ALL
                 SELECT o.thing, CASE i.type WHEN 'scalar' THEN 'SELECT ' ELSE '' END || i.sql
                 FROM gloss._lib.here o JOIN __ducklake_metadata_lake.ducklake_macro_impl i ON i.macro_id = o.object_id)
  WHERE thing.schema_name <> 'gloss' AND thing IN (SELECT unnest(getvariable('model_defined')))),
n AS MATERIALIZED (SELECT t.thing, n.thing AS needs FROM t, gloss._lib.names(t.sql) n)
SELECT DISTINCT thing, 'reads', needs FROM n WHERE needs.schema_name <> '' AND NOT (needs.schema_name = 'gloss' AND needs.kind LIKE '% macro')
UNION ALL
-- Without its schema a name is, as the engine finds it, the one beside the view, else the one in `main`; one that is there
-- before one that went. A macro's text is looked up in `main` only: beside what calls it the engine looks too, and that is not one answer.
SELECT n.thing, 'reads', arg_min(o.thing, CASE WHEN o.end_snapshot IS NULL THEN 0 ELSE 2 END + CASE WHEN o.thing.schema_name = 'main' THEN 1 ELSE 0 END)
FROM n JOIN gloss._lib.named o ON o.thing.object_name = n.needs.object_name AND o.thing.kind = n.needs.kind
 AND ((o.thing.schema_name, o.thing.part) = ('main', '') OR (n.thing.kind = 'table or view' AND (o.thing.schema_name, o.thing.part) = (n.thing.schema_name, n.thing.part)))
WHERE n.needs.schema_name = '' GROUP BY n.thing, n.needs;
-- Who is filled by whom: the newest comment on each view, also where it was stated on the view that had the name before.
INSERT INTO gloss_model.edge
SELECT gloss._lib.thing(t.schema_name, t.part, t.object_name, 'table'), 'filled by', thing
FROM (SELECT o.thing, gloss._lib.asked(CASE WHEN json_valid(c.value) THEN c.value::JSON->'table' END) AS t
      FROM (SELECT n.thing, arg_max_null(t.value, t.begin_snapshot) AS value
            FROM __ducklake_metadata_lake.ducklake_tag t
            JOIN (SELECT object_id, arg_max(thing, begin_snapshot) AS thing FROM gloss._lib.named WHERE schema_id IN (SELECT schema_id FROM gloss.schemas) GROUP BY 1) n USING (object_id)
            WHERE t.key = 'comment' GROUP BY 1) c JOIN gloss._lib.here o USING (thing) WHERE o.kind = 'view')
WHERE t IS NOT NULL;
-- The columns of a view, and what each is made from, can change with its own text and with the definition of anything it
-- reads, through everything between. Those views are asked from the engine again, by their names in a variable, so that
-- it binds them and no other; at the first fill, all of them. The engine names a part of a schema by the part alone and says whose it is in duckdb_schemas().
SET VARIABLE model_again = (SELECT coalesce(list(thing), [])
  FROM gloss._lib.reached(list_transform(getvariable('model_defined'), lambda t: {'thing': t, 'by_rows': false, 'by_definition': true}), false));
SET VARIABLE model_names = (SELECT coalesce(list(object_name), []) FROM gloss._lib.here WHERE kind = 'view' AND thing IN (SELECT unnest(getvariable('model_again'))));
DELETE FROM gloss_model.column WHERE thing IN (SELECT unnest(getvariable('model_again')));
INSERT INTO gloss_model.column
SELECT o.thing, c.column_index, c.column_name, lower(c.data_type)
FROM duckdb_columns() c JOIN duckdb_schemas() s ON s.oid = c.schema_oid
JOIN gloss._lib.here o ON o.kind = 'view' AND o.object_name = c.table_name AND o.schema_name = coalesce(s.parent_schema, c.schema_name)
                      AND o.part = CASE WHEN s.parent_schema IS NULL THEN '' ELSE c.schema_name END
WHERE c.database_name = 'lake' AND (getvariable('model_at') < 0 OR c.table_name IN getvariable('model_names')) AND o.thing IN (SELECT unnest(getvariable('model_again')));
-- With their columns known, the same views are read by polyglot-sql, each given the columns of what it names.
DELETE FROM gloss_model.column_edge WHERE thing IN (SELECT unnest(getvariable('model_again')));
INSERT INTO gloss_model.column_edge FROM gloss._lib.step(getvariable('model_again'));
DELETE FROM gloss_model.at;
INSERT INTO gloss_model.at SELECT snapshot_id, schema_version FROM __ducklake_metadata_lake.ducklake_snapshot
WHERE snapshot_id = getvariable('model_to');
