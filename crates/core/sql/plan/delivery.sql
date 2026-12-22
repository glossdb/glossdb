-- The check runs on a separate connection, so the load must have committed. Every successful build
-- of the source is in the same snapshot, even if no rows changed. A refused delivery has none.
SELECT 'INSERT INTO ' || gloss._lib.sql_name(schema_name, '_gloss', 'result')
       || ' SELECT ''check'', part, object_name, '''', ''rows'', found.rows_found, found.error, loaded'
       || ' FROM (SELECT part, object_name, loaded, gloss_check(schema_name, object_name, loaded) AS found'
       || ' FROM _gloss_delivery CROSS JOIN gloss._lib.last_delivery(' || gloss._lib.lit(schema_name) || ')'
       || ' WHERE schema_name = ' || gloss._lib.lit(schema_name) || ' AND loaded > getvariable(''base''))' AS run
FROM _gloss_delivery WHERE due GROUP BY schema_name;
