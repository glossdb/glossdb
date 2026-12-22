-- The checks of each loaded schema that read a file, to run now and record with the load. DuckDB accepts such a check
-- and cannot write its plan; for a check that names something missing it gives a binder or catalog error instead.
-- The check runs on another connection, so the load is committed. `loaded`: the snapshot of the latest successful
-- load of the schema; where the load of this call failed, it is not after `base` and nothing is recorded.
-- The checks of the loaded schemas are selected first: DuckDB would otherwise ask for the plan of every check of the lake.
WITH c AS MATERIALIZED (FROM gloss._lib.check_views SEMI JOIN _gloss_due USING (schema_name))
SELECT 'INSERT INTO ' || gloss._lib.sql_name(schema_name, '_gloss', 'result')
       || ' SELECT ''check'', ''_checks'', object_name, '''', ''rows'', found.rows_found, found.error, loaded'
       || ' FROM (SELECT object_name, loaded, gloss_check(' || gloss._lib.lit(schema_name) || ', object_name, loaded) AS found'
       || ' FROM (SELECT unnest([' || string_agg(gloss._lib.lit(object_name), ', ') || ']) AS object_name), gloss._lib.last_delivery(' || gloss._lib.lit(schema_name) || ')'
       || ' WHERE loaded > getvariable(''base''))' AS run
FROM c WHERE (json_serialize_plan('FROM ' || gloss._lib.sql_name(schema_name, part, object_name))::JSON->>'error_type') NOT IN ('binder', 'catalog')
GROUP BY schema_name;
