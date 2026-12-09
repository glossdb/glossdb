-- Generates what the pass reads of the metadata of its sources and contracts, each asked by its name: what the
-- comments on their schemas, tables and views ask the server to do; the newest outcome of what the server did for
-- them; the loads asked for. The pass's sources and contracts are remembered for the answer.
SELECT unnest([
  -- the facts of a source or contract are read the first time a pass of this call works on it
  coalesce('INSERT INTO _gloss_fact_all ' || string_agg('SELECT schema_name, part, object_name, column_name, property, value FROM gloss.object_fact WHERE schema_name = ' || gloss.lit(schema_name), ' UNION ALL ' ORDER BY schema_name)
             FILTER (schema_name NOT IN (SELECT schema_name FROM _gloss_worked)), 'SELECT 1 WHERE false'),
  -- what the pass reads of them: the facts on tables and views, and what is stated on the schema itself, which
  -- the pass has read already (_gloss_rows_schema_comment)
  'CREATE OR REPLACE TEMP TABLE _gloss_fact AS FROM _gloss_fact_all WHERE column_name = '''' AND schema_name IN (SELECT schema_name FROM _gloss_unit)
   UNION ALL
   SELECT c.schema_name, '''', '''', '''', k.key, k.value
   FROM (FROM _gloss_rows_schema_comment WHERE schema_name IN (SELECT schema_name FROM _gloss_unit)
         QUALIFY row_number() OVER (PARTITION BY schema_name ORDER BY snapshot_id DESC, rowid DESC) = 1) c,
        json_each(CASE WHEN c.comment IS NULL THEN ''{}'' WHEN coalesce(TRY(json_type(c.comment)), '''') = ''OBJECT'' THEN c.comment ELSE json_object(''description'', c.comment) END) k',
  'CREATE OR REPLACE TEMP TABLE _gloss_result AS ' || string_agg('FROM gloss.result_now(' || gloss.lit(schema_name) || ')', ' UNION ALL ' ORDER BY schema_name),
  'CREATE OR REPLACE TEMP TABLE _gloss_load AS SELECT schema_name, snapshot_id FROM _gloss_rows_load WHERE schema_name IN (SELECT schema_name FROM _gloss_unit)',
  'INSERT INTO _gloss_worked SELECT schema_name FROM _gloss_unit ANTI JOIN _gloss_worked USING (schema_name)']) AS run
FROM _gloss_unit HAVING count(*) > 0;
