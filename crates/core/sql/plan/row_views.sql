-- Generates the row view of a table or of a view that is an output, <schema>._rows.<table>: every row with the stated filters it breaks,
-- and `key: repeats` where another row has the same stated key. `left_out` holds those of them that were stated to
-- leave the row out of an output (`leave_out`, on the column for its filters, on the table for its key); a rule not
-- named there marks its rows and passes them on.
-- The text holds each stated filter with its value, so the view read AT (VERSION => n) gives the filters of
-- then on the rows of then. Written after a call, for the sources and contracts it concerns, when a table has no such view or the view's stored text is not
-- this text: a filter stated, changed or withdrawn rewrites it.
-- The part `_rows` is the server's, made with the schema: a row view has its table's name, and one whose table or
-- output is gone is dropped.
WITH lo AS (
  SELECT schema_name, object_name, column_name, unnest(CASE WHEN json_type(value) = 'ARRAY' THEN TRY(from_json(value, '["VARCHAR"]')) END) AS property
  FROM _gloss_fact WHERE part = '' AND property = 'leave_out'),
f AS (
  SELECT schema_name, object_name, column_name, property, value, CASE WHEN property <> 'references' THEN coalesce(value->>'column', value->'when'->>'column') END AS other,
         (schema_name, object_name, column_name, property) IN (FROM lo) AS out
  FROM _gloss_fact
  WHERE part = '' AND column_name <> '' AND property IN ('required', 'allowed_values', 'minimum', 'maximum', 'pattern', 'references')),
-- each filter as the expression that names it where a row breaks it
c AS (
  SELECT f.schema_name, f.object_name, f.column_name, f.property, f.out,
         'CASE WHEN ' || CASE WHEN f.property = 'references' THEN
           -- a relationship: the value is filled and the other table's column does not hold it
           '_gloss_t.' || gloss._lib.ident(f.column_name) || ' IS NOT NULL AND _gloss_t.' || gloss._lib.ident(f.column_name) || ' NOT IN (SELECT ' || gloss._lib.ident(f.value->>'column')
           || ' FROM ' || gloss._lib.sql_name(gloss._lib.referenced(f.value).schema_name, gloss._lib.referenced(f.value).part, gloss._lib.referenced(f.value).object_name)
           || ' WHERE ' || gloss._lib.ident(f.value->>'column') || ' IS NOT NULL)'
         ELSE 'gloss._lib.breaks_' || f.property || '(_gloss_t.' || gloss._lib.ident(f.column_name) || ', ' || gloss._lib.lit(f.value::VARCHAR) || '::JSON'
         || CASE WHEN f.other IS NOT NULL THEN ', r := {' || gloss._lib.lit(f.other) || ': _gloss_t.' || gloss._lib.ident(f.other) || '}' ELSE '' END
         || ')' END || ' THEN ' || gloss._lib.lit(f.column_name || ': ' || f.property) || ' END' AS marks
  FROM f),
-- a key may be stated twice, on the build view and on the table: the columns in one order, and one key chosen the same way in every pass
k AS (
  SELECT schema_name, object_name, (schema_name, object_name, '', 'key') IN (FROM lo) AS out,
         'CASE WHEN count(*) OVER (PARTITION BY ' || list_transform(list_sort(arg_min(key, list_sort(key)::VARCHAR)), lambda c: '_gloss_t.' || gloss._lib.ident(c)).list_aggr('string_agg', ', ')
         || ') > 1 THEN ''key: repeats'' END' AS marks
  FROM _gloss_key GROUP BY 1, 2),
-- A rule that leaves out is written into both lists. The engine refuses `breaks` narrowed in the same select where
-- a relationship's subquery is in it, and a select around this one would hide the table's columns from the lineage.
g AS (
  SELECT o.schema_name, o.object_name, o.snapshot_id,
         'SELECT _gloss_t.*, list_filter([' || concat_ws(', ', string_agg(c.marks, ', ' ORDER BY c.column_name, c.property), any_value(k.marks))
         || ']::VARCHAR[], lambda x: x IS NOT NULL) AS breaks, list_filter([' || concat_ws(', ', string_agg(c.marks, ', ' ORDER BY c.column_name, c.property) FILTER (c.out), any_value(k.marks) FILTER (k.out))
         || ']::VARCHAR[], lambda x: x IS NOT NULL) AS left_out FROM ' || gloss._lib.sql_name(o.schema_name, '', o.object_name) || ' _gloss_t' AS body
  FROM gloss.objects o LEFT JOIN c ON (c.schema_name, c.object_name) = (o.schema_name, o.object_name)
       LEFT JOIN k ON (k.schema_name, k.object_name) = (o.schema_name, o.object_name)
  WHERE o.part = '' AND o.schema_name <> 'gloss'
    AND EXISTS (FROM gloss.schemas p WHERE p.schema_name = o.schema_name AND p.part = '_rows')
    AND o.schema_name IN (SELECT schema_name FROM _gloss_schema)
  GROUP BY o.schema_name, o.object_name, o.snapshot_id
  -- written when a first rule is stated; from then on it stays with its table, whatever is stated or withdrawn
  HAVING count(c.marks) > 0 OR any_value(k.marks) IS NOT NULL
      OR EXISTS (FROM gloss.objects v WHERE v.kind = 'view' AND (v.schema_name, v.part, v.object_name) = (o.schema_name, '_rows', o.object_name)))
SELECT 'filters' AS kind, g.schema_name, '_rows' AS part, g.object_name,
       'CREATE OR REPLACE VIEW ' || gloss._lib.sql_name(g.schema_name, '_rows', g.object_name) || ' AS ' || g.body AS run
FROM g
WHERE coalesce((SELECT w.sql FROM gloss.objects v JOIN __ducklake_metadata_lake.ducklake_view w ON w.view_id = v.object_id AND w.end_snapshot IS NULL
                WHERE v.kind = 'view' AND (v.schema_name, v.part, v.object_name) = (g.schema_name, '_rows', g.object_name)), '')
      <> json_deserialize_sql(json_serialize_sql(g.body))
UNION ALL
SELECT 'filters', v.schema_name, v.part, v.object_name, 'DROP VIEW ' || gloss._lib.sql_name(v.schema_name, v.part, v.object_name)
FROM gloss.objects v
WHERE v.kind = 'view' AND v.part = '_rows'
  AND v.schema_name IN (SELECT schema_name FROM _gloss_schema)
  AND NOT EXISTS (FROM gloss.objects o WHERE (o.schema_name, o.part, o.object_name) = (v.schema_name, '', v.object_name));
