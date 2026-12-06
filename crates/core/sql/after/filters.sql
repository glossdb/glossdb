-- Generates the row view of a table or of a view that is an output, <schema>._checks.<table>_checked: every row with the stated filters it breaks.
-- The text names the columns that carry a filter, and the column a filter refers to; the stated values are read by
-- gloss.stated when the view is queried. Written in a run, when a table has no such view or the view's stored text
-- is not this text: a filter stated or withdrawn rewrites it, a changed value does not.
WITH f AS (
  SELECT schema_name, object_name, column_name, property, coalesce(value->>'column', value->'when'->>'column') AS other
  FROM gloss.fact_now
  WHERE part = '' AND column_name <> '' AND property IN ('required', 'allowed_values', 'minimum', 'maximum', 'pattern')),
g AS (
  SELECT o.schema_name, o.object_name, o.changed,
         'SELECT _gloss_t.*, list_filter([' || coalesce(string_agg(
             'CASE WHEN gloss.breaks_' || f.property || '(_gloss_t.' || gloss.ident(f.column_name) || ', s.m[' || gloss.lit(f.column_name || '.' || f.property) || ']'
             || CASE WHEN f.other IS NOT NULL THEN ', r := {' || gloss.lit(f.other) || ': _gloss_t.' || gloss.ident(f.other) || '}' ELSE '' END
             || ') THEN ' || gloss.lit(f.column_name || ': ' || f.property) || ' END', ', ' ORDER BY f.column_name, f.property), '')
         || ']::VARCHAR[], lambda x: x IS NOT NULL) AS breaks FROM ' || gloss.sql_name(o.schema_name, '', o.object_name)
         || ' _gloss_t, (SELECT gloss.stated(' || gloss.lit(o.schema_name) || ', ' || gloss.lit(o.object_name) || ') AS m) s' AS body
  FROM gloss.object o LEFT JOIN f ON (f.schema_name, f.object_name) = (o.schema_name, o.object_name)
  WHERE o.live AND o.part = '' AND o.schema_name <> 'gloss'
    AND EXISTS (FROM gloss.schema_path p WHERE p.schema_name = o.schema_name AND p.part = '_checks')
    AND o.schema_name IN (SELECT schema_name FROM _gloss_unit)
  GROUP BY o.schema_name, o.object_name, o.changed)
SELECT 'filters' AS kind, g.schema_name, '_checks' AS part, g.object_name || '_checked' AS object_name,
       'CREATE OR REPLACE VIEW ' || gloss.sql_name(g.schema_name, '_checks', g.object_name || '_checked') || ' AS ' || g.body AS run
FROM g
WHERE coalesce((SELECT w.sql FROM gloss.object v JOIN __ducklake_metadata_lake.ducklake_view w ON w.view_id = v.id AND w.end_snapshot IS NULL
                WHERE v.live AND v.kind = 'view' AND (v.schema_name, v.part, v.object_name) = (g.schema_name, '_checks', g.object_name || '_checked')), '')
      <> json_deserialize_sql(json_serialize_sql(g.body))
  -- a view the engine refused is tried again when the table changes, not in every pass
  AND NOT EXISTS (FROM gloss.result_now r WHERE r.kind = 'filters' AND r.error IS NOT NULL AND r.base >= (SELECT u.changed FROM _gloss_unit u WHERE u.schema_name = g.schema_name)
                  AND (r.schema_name, r.part, r.object_name) = (g.schema_name, '_checks', g.object_name || '_checked'));
