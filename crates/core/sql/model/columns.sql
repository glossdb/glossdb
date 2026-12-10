-- Generates the statements that bring gloss_model.column and gloss_model.column_edge up to the lake. A view's
-- columns, and what each is made from, can change when its own
-- text is new or when the definition of anything it reads changed, through every view between: a table that got or
-- lost a column, a table or view that came, went or was replaced. Those views are asked from the engine again, by
-- their names as values, so that it binds them and no other; at the first fill, all of them. With their columns
-- known, the same views are read by polyglot-sql, each given the columns of what it names.
WITH RECURSIVE changed AS (
  -- by name: what came or went since `at`, and the tables whose columns did
  SELECT schema_name, part, object_name FROM gloss._lib.named WHERE begin_snapshot > getvariable('model_at') OR end_snapshot > getvariable('model_at')
  UNION
  SELECT o.schema_name, o.part, o.object_name FROM __ducklake_metadata_lake.ducklake_column c JOIN gloss.objects o ON o.object_id = c.table_id
  WHERE c.begin_snapshot > getvariable('model_at') OR c.end_snapshot > getvariable('model_at')),
again(object_id) AS (
  SELECT object_id FROM gloss.objects WHERE kind = 'view' AND snapshot_id > getvariable('model_at')
  UNION
  SELECT e.view_id FROM changed c JOIN gloss._lib.edge e ON (e.in_schema, e.in_part, e.in_object) = (c.schema_name, c.part, c.object_name)
  UNION
  SELECT e.view_id FROM again a JOIN gloss.objects o ON o.object_id = a.object_id
  JOIN gloss._lib.edge e ON (e.in_schema, e.in_part, e.in_object) = (o.schema_name, o.part, o.object_name))
SELECT unnest([
  'DELETE FROM gloss_model.column WHERE view_id IN (' || string_agg(a.object_id::VARCHAR, ', ') || ')',
  -- the engine names a part of a schema by the part alone and says whose it is in duckdb_schemas()
  'INSERT INTO gloss_model.column SELECT o.object_id, c.column_index, c.column_name, lower(c.data_type)
   FROM duckdb_columns() c JOIN duckdb_schemas() s ON s.oid = c.schema_oid
   JOIN gloss.objects o ON o.kind = ''view'' AND o.object_name = c.table_name AND o.schema_name = coalesce(s.parent_schema, c.schema_name)
                       AND o.part = CASE WHEN s.parent_schema IS NULL THEN '''' ELSE c.schema_name END
   WHERE c.database_name = ''lake'''
    || CASE WHEN getvariable('model_at') < 0 THEN '' ELSE
       ' AND c.table_name IN (' || string_agg(DISTINCT gloss._lib.lit(o.object_name), ', ') || ')'
       || ' AND o.object_id IN (' || string_agg(a.object_id::VARCHAR, ', ') || ')' END,
  'DELETE FROM gloss_model.column_edge WHERE view_id IN (' || string_agg(a.object_id::VARCHAR, ', ') || ')',
  'INSERT INTO gloss_model.column_edge
   SELECT o.object_id, s.column_name, s.basis, s.made_by, s.in_schema, s.in_part, s.in_object, s.in_column
   FROM gloss._lib.step([' || string_agg(a.object_id::VARCHAR, ', ') || ']) s JOIN gloss.objects o USING (schema_name, part, object_name)']) AS run
FROM again a JOIN gloss.objects o USING (object_id) HAVING count(*) > 0;
