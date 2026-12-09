-- Generates `gloss.<table>` for each table of the metadata: the rows of every source and contract, each with the
-- schema it is about, its snapshot and its place among the rows written (`rowid`). Written when the schemas there are differ from those its stored text names:
-- a schema came or went.
WITH s AS (SELECT schema_name FROM gloss.schema_path WHERE live AND part = '' AND schema_name NOT IN ('gloss', 'main')),
g AS (
  SELECT m.table_name,
         'SELECT NULL::VARCHAR AS schema_name, '
         || list_transform(map_entries(m.columns), lambda e: 'NULL::' || e.value || ' AS ' || gloss.ident(e.key)).list_aggr('string_agg', ', ')
         || ', NULL::BIGINT AS snapshot_id, NULL::BIGINT AS rowid WHERE false'
         || coalesce((SELECT string_agg(' UNION ALL SELECT ' || gloss.lit(s.schema_name) || ', *, snapshot_id, rowid FROM '
                                        || gloss.sql_name(s.schema_name, '_gloss', m.table_name), '' ORDER BY s.schema_name) FROM s), '') AS body
  FROM gloss.metadata() m)
SELECT 'CREATE OR REPLACE VIEW gloss.' || gloss.ident(g.table_name) || ' AS ' || g.body AS run
FROM g
WHERE coalesce((SELECT w.sql FROM gloss.object v JOIN __ducklake_metadata_lake.ducklake_view w ON w.view_id = v.object_id AND w.end_snapshot IS NULL
                WHERE v.live AND v.kind = 'view' AND (v.schema_name, v.part, v.object_name) = ('gloss', '', g.table_name)), '')
      <> json_deserialize_sql(json_serialize_sql(g.body))
ORDER BY 1;
