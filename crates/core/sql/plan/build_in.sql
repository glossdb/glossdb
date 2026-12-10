-- Generates the statements of each due build, in the order to fill the tables. First what its view delivers now,
-- read once into a temporary table.
SELECT 'build' AS kind, schema_name, part, object_name,
       'CREATE OR REPLACE TEMP TABLE ' || delivered || ' AS FROM ' || gloss._lib.sql_name(schema_name, part, object_name) AS run
FROM _gloss_build WHERE delivered = getvariable('delivered');
