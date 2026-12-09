-- Generates the row view of a table or of a view that is an output, <schema>._checks.<table>_checked: every row with the stated filters it breaks,
-- and `key: repeats` where another row has the same stated key.
-- The text holds each stated filter with its value, so the view read AT (VERSION => n) gives the filters of
-- then on the rows of then. Written in a run, when a table has no such view or the view's stored text is not
-- this text: a filter stated, changed or withdrawn rewrites it.
-- A row view whose table or output is gone is dropped.
WITH f AS (
  SELECT schema_name, object_name, column_name, property, value, CASE WHEN property <> 'references' THEN coalesce(value->>'column', value->'when'->>'column') END AS other
  FROM gloss.object_fact
  WHERE part = '' AND column_name <> '' AND property IN ('required', 'allowed_values', 'minimum', 'maximum', 'pattern', 'references')),
g AS (
  SELECT o.schema_name, o.object_name, o.snapshot_id,
         'SELECT _gloss_t.*, list_filter([' || concat_ws(', ', string_agg(
             'CASE WHEN ' || CASE WHEN f.property = 'references' THEN
               -- a relationship: the value is filled and the other table's column does not hold it
               '_gloss_t.' || gloss.ident(f.column_name) || ' IS NOT NULL AND _gloss_t.' || gloss.ident(f.column_name) || ' NOT IN (SELECT ' || gloss.ident(f.value->>'column')
               || ' FROM ' || gloss.sql_name(gloss.referenced(f.value).schema_name, gloss.referenced(f.value).part, gloss.referenced(f.value).object_name)
               || ' WHERE ' || gloss.ident(f.value->>'column') || ' IS NOT NULL)'
             ELSE 'gloss.breaks_' || f.property || '(_gloss_t.' || gloss.ident(f.column_name) || ', ' || gloss.lit(f.value::VARCHAR) || '::JSON'
             || CASE WHEN f.other IS NOT NULL THEN ', r := {' || gloss.lit(f.other) || ': _gloss_t.' || gloss.ident(f.other) || '}' ELSE '' END
             || ')' END || ' THEN ' || gloss.lit(f.column_name || ': ' || f.property) || ' END', ', ' ORDER BY f.column_name, f.property),
             -- a key may be stated twice, on the build view and on the table: the columns in one order, and one key chosen the same way in every pass
             (SELECT 'CASE WHEN count(*) OVER (PARTITION BY ' || list_transform(list_sort(k.key), lambda c: '_gloss_t.' || gloss.ident(c)).list_aggr('string_agg', ', ') || ') > 1 THEN ''key: repeats'' END'
              FROM gloss.key_now k WHERE (k.schema_name, k.object_name) = (o.schema_name, o.object_name) ORDER BY list_sort(k.key)::VARCHAR LIMIT 1))
         || ']::VARCHAR[], lambda x: x IS NOT NULL) AS breaks FROM ' || gloss.sql_name(o.schema_name, '', o.object_name)
         || ' _gloss_t' AS body
  FROM gloss.object o LEFT JOIN f ON (f.schema_name, f.object_name) = (o.schema_name, o.object_name)
  WHERE o.live AND o.part = '' AND o.schema_name <> 'gloss'
    AND EXISTS (FROM gloss.schema_path p WHERE p.schema_name = o.schema_name AND p.part = '_checks')
    AND o.schema_name IN (SELECT schema_name FROM _gloss_unit)
  GROUP BY o.schema_name, o.object_name, o.snapshot_id)
SELECT 'filters' AS kind, g.schema_name, '_checks' AS part, g.object_name || '_checked' AS object_name,
       'CREATE OR REPLACE VIEW ' || gloss.sql_name(g.schema_name, '_checks', g.object_name || '_checked') || ' AS ' || g.body AS run
FROM g
WHERE coalesce((SELECT w.sql FROM gloss.object v JOIN __ducklake_metadata_lake.ducklake_view w ON w.view_id = v.object_id AND w.end_snapshot IS NULL
                WHERE v.live AND v.kind = 'view' AND (v.schema_name, v.part, v.object_name) = (g.schema_name, '_checks', g.object_name || '_checked')), '')
      <> json_deserialize_sql(json_serialize_sql(g.body))
  -- a view the engine refused is tried again when the table changes, not in every pass
  AND NOT EXISTS (FROM _gloss_result r WHERE r.kind = 'filters' AND r.error IS NOT NULL AND r.built_snapshot_id >= (SELECT u.changed_snapshot_id FROM _gloss_unit u WHERE u.schema_name = g.schema_name)
                  AND (r.schema_name, r.part, r.object_name) = (g.schema_name, '_checks', g.object_name || '_checked'))
UNION ALL
SELECT 'filters', v.schema_name, v.part, v.object_name, 'DROP VIEW ' || gloss.sql_name(v.schema_name, v.part, v.object_name)
FROM gloss.object v
WHERE v.live AND v.kind = 'view' AND v.part = '_checks' AND v.object_name LIKE '%\_checked' ESCAPE '\'
  AND v.schema_name IN (SELECT schema_name FROM _gloss_unit)
  AND NOT EXISTS (FROM gloss.object o WHERE o.live AND (o.schema_name, o.part, o.object_name || '_checked') = (v.schema_name, '', v.object_name));
