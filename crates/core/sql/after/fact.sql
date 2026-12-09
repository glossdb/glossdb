-- Generates what the pass reads of the metadata of its sources and contracts, each asked by its name: what the
-- comments on their schemas, tables and views ask the server to do; the newest outcome of what the server did for
-- them; the loads asked for. The pass's sources and contracts are remembered for the answer.
SELECT unnest([
  'CREATE OR REPLACE TEMP TABLE _gloss_fact AS ' || coalesce(string_agg('SELECT schema_name, part, object_name, column_name, property, value FROM gloss.fact(' || gloss.lit(schema_name) || ') WHERE column_name = ''''', ' UNION ALL ' ORDER BY schema_name),
     'SELECT NULL::VARCHAR AS schema_name, NULL::VARCHAR AS part, NULL::VARCHAR AS object_name, NULL::VARCHAR AS column_name, NULL::VARCHAR AS property, NULL::JSON AS value WHERE false'),
  'CREATE OR REPLACE TEMP TABLE _gloss_result AS ' || string_agg('FROM gloss.result_now(' || gloss.lit(schema_name) || ')', ' UNION ALL ' ORDER BY schema_name),
  'CREATE OR REPLACE TEMP TABLE _gloss_load AS ' || string_agg('SELECT schema_name, snapshot_id FROM gloss.rows(' || gloss.lit(schema_name) || ', ''load'')', ' UNION ALL ' ORDER BY schema_name),
  'INSERT INTO _gloss_worked SELECT schema_name FROM _gloss_unit ANTI JOIN _gloss_worked USING (schema_name)']) AS run
FROM _gloss_unit HAVING count(*) > 0;
