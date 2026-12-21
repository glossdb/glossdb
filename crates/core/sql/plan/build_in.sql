-- Generates the statements of each due build, in the order to fill the tables. First what its view delivers now,
-- read once into a temporary table. The engine's reader keeps the lines it rejects (`store_rejects`) in two
-- temporary tables of the connection, which grow with every read: they are emptied before the read, so that after
-- it they hold this delivery's lines and no other.
SELECT run FROM (
  SELECT -1 AS position, 'SELECT error(' || gloss._lib.lit(problem) || ')' AS run
  FROM _gloss_build WHERE delivered = getvariable('delivered') AND problem IS NOT NULL
  UNION ALL
  SELECT 0 AS position, 'TRUNCATE temp.' || table_name AS run FROM duckdb_tables()
  WHERE database_name = 'temp' AND table_name IN ('reject_errors', 'reject_scans')
  UNION ALL
  SELECT 1, 'CREATE OR REPLACE TEMP TABLE ' || delivered || ' AS FROM ' || gloss._lib.sql_name(schema_name, part, object_name)
  FROM _gloss_build WHERE delivered = getvariable('delivered'))
ORDER BY position, run;
