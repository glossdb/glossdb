-- Generates the read of what is stated in the sources and contracts the call concerns, each asked by its name:
-- their facts, and the stated key of each table and output.
SELECT unnest([
  'CREATE OR REPLACE TEMP TABLE _gloss_fact AS ' || string_agg('FROM gloss.facts(' || gloss._lib.lit(schema_name) || ')', ' UNION ALL ' ORDER BY schema_name),
  'CREATE OR REPLACE TEMP TABLE _gloss_key AS ' || string_agg('SELECT ' || gloss._lib.lit(schema_name) || ' AS schema_name, * FROM gloss._lib.keys(' || gloss._lib.lit(schema_name) || ')', ' UNION ALL ' ORDER BY schema_name)]) AS run
FROM _gloss_schema HAVING count(*) > 0;
