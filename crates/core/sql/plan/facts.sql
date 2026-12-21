-- Generates the read of what is stated in the sources and contracts the call concerns, each asked by its name:
-- their facts, the stated key of each table and output, and the row views
-- whose newest outcome is a refusal.
SELECT unnest([
  'CREATE OR REPLACE TEMP TABLE _gloss_fact AS ' || string_agg('FROM gloss._lib.facts(' || gloss._lib.lit(schema_name) || ')', ' UNION ALL ' ORDER BY schema_name),
  'CREATE OR REPLACE TEMP TABLE _gloss_key AS ' || string_agg('SELECT ' || gloss._lib.lit(schema_name) || ' AS schema_name, * FROM gloss._lib.keys_in(' || gloss._lib.lit(schema_name)
    || ', (SELECT list(f) FROM _gloss_fact f WHERE f.schema_name = ' || gloss._lib.lit(schema_name) || '))', ' UNION ALL ' ORDER BY schema_name),
  'CREATE OR REPLACE TEMP TABLE _gloss_refused AS ' || string_agg('SELECT schema_name, part, object_name FROM gloss._lib.rows(' || gloss._lib.lit(schema_name)
    || ', ''result'') WHERE kind = ''filters'' GROUP BY ALL HAVING arg_max_null(error, built_snapshot_id) IS NOT NULL', ' UNION ALL ' ORDER BY schema_name)]) AS run
FROM _gloss_schema HAVING count(*) > 0;
