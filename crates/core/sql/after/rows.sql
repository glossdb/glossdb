-- Generates the read of what the pass needs to see whether its sources and contracts are up to date: their runs,
-- the comments on their schemas, the loads asked for. Each table is named as it is, `<schema>._gloss.<table>`, so
-- the lake gives each row's snapshot; the tables and their columns are those of gloss.metadata().
SELECT 'CREATE OR REPLACE TEMP TABLE _gloss_rows_' || m.table_name || ' AS '
       || coalesce((SELECT string_agg('SELECT ' || gloss.lit(k.schema_name) || ' AS schema_name, snapshot_id, rowid, * FROM ' || gloss.ident(k.schema_name) || '._gloss.' || m.table_name,
                                      ' UNION ALL ' ORDER BY k.schema_name) FROM _gloss_candidate k),
                   'SELECT NULL::VARCHAR AS schema_name, NULL::BIGINT AS snapshot_id, NULL::BIGINT AS rowid'
                   || array_to_string(list_transform(map_entries(m.columns), lambda e: ', NULL::' || e.value || ' AS ' || e.key), '') || ' WHERE false') AS run
FROM gloss.metadata() m WHERE m.table_name IN ('run', 'schema_comment', 'load');
