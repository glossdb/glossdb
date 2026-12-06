-- Generates the first step of each due build: what its view delivers now, read once into a temporary table.
SELECT 'build' AS kind, schema_name, part, object_name,
       'CREATE OR REPLACE TEMP TABLE ' || delivered || ' AS FROM ' || gloss.sql_name(schema_name, part, object_name) AS run
FROM _gloss_build;
