-- Brings the model up to the lake, from the snapshot `model_at` it stands at to `model_to`.
-- What was defined since: what came or went, and the tables whose columns did.
SET VARIABLE model_defined = (SELECT coalesce(list(DISTINCT thing), []) FROM (
  SELECT thing FROM gloss._lib.named WHERE begin_snapshot > getvariable('model_at') OR end_snapshot > getvariable('model_at')
  UNION ALL
  SELECT o.thing FROM __ducklake_metadata_lake.ducklake_column c JOIN gloss._lib.here o ON o.object_id = c.table_id
  WHERE c.begin_snapshot > getvariable('model_at') OR c.end_snapshot > getvariable('model_at')));
-- The result of a check that is no longer there goes with the check.
DELETE FROM gloss_model.check_result
WHERE (schema_name, object_name) NOT IN (SELECT (schema_name, object_name) FROM gloss._lib.here WHERE kind = 'view' AND part = '_checks');
-- Who reads whom: the texts of the views and macros among it, a macro's in each of its forms. The server's own are not
-- read, and its macros are no part of the graph, like the engine's functions.
DELETE FROM gloss_model.edge WHERE relationship = 'filled by' OR thing IN (SELECT unnest(getvariable('model_defined')));
INSERT INTO gloss_model.edge
WITH t AS MATERIALIZED (
  SELECT * FROM (SELECT o.thing, v.sql FROM gloss._lib.here o JOIN __ducklake_metadata_lake.ducklake_view v ON v.view_id = o.object_id AND v.end_snapshot IS NULL
                 UNION ALL
                 SELECT o.thing, CASE i.type WHEN 'scalar' THEN 'SELECT ' ELSE '' END || i.sql
                 FROM gloss._lib.here o JOIN __ducklake_metadata_lake.ducklake_macro_impl i ON i.macro_id = o.object_id)
  WHERE thing.schema_name <> 'gloss' AND thing IN (SELECT unnest(getvariable('model_defined'))))
SELECT DISTINCT t.thing, 'reads', n.thing FROM t, gloss._lib.names(t.sql) n
-- a call is of a macro where the lake has or had one there: `k.upper()` is the engine's function on a column
WHERE n.thing.kind = 'table or view' OR (n.thing.schema_name <> 'gloss' AND n.thing IN (SELECT thing FROM gloss._lib.named));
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
-- reads, through everything between. All of those are read again (model/again.sql).
SET VARIABLE model_again = (SELECT coalesce(list(thing), [])
  FROM gloss._lib.reached(list_transform(getvariable('model_defined'), lambda t: {'thing': t, 'by_rows': false, 'by_definition': true}), false));
