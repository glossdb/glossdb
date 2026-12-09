-- Generates the statements that bring each due kept table up to date from what its view delivered: a column that
-- is new is added, then the rows are merged by the key (`full`, `patch`) or inserted (`append`). Only `full` removes
-- the rows its delivery does not hold.
WITH b AS (
  SELECT d.*, gloss.sql_name(schema_name, part, object_name) AS v, gloss.sql_name(target[1], target[2], target[3]) AS t,
         EXISTS (FROM gloss.object o WHERE o.live AND [o.schema_name, o.part, o.object_name] = d.target) AS there,
         -- an empty part of a key is a value: such a row is matched, not added again at each delivery
         list_transform(key, lambda k: 't.' || gloss.ident(k) || ' IS NOT DISTINCT FROM s.' || gloss.ident(k)).list_aggr('string_agg', ' AND ') AS match,
         -- the delivery's columns beside the key, and those of them the table does not have yet
         (SELECT list(c.column_name ORDER BY c.column_index) FROM duckdb_columns() c
          WHERE c.database_name = 'temp' AND c.table_name = d.delivered AND NOT list_contains(coalesce(d.key, []), c.column_name)) AS others,
         (SELECT list('ADD COLUMN ' || gloss.ident(c.column_name) || ' ' || c.data_type ORDER BY c.column_index) FROM duckdb_columns() c
          WHERE c.database_name = 'temp' AND c.table_name = d.delivered
            AND NOT EXISTS (FROM gloss.column n WHERE n.kind = 'table' AND [n.schema_name, n.part, n.object_name] = d.target AND n.column_name = c.column_name)) AS added,
         -- the delivery's columns the table has already, and the parts of the stated key the table does not have
         (SELECT list(c.column_name ORDER BY c.column_index) FROM duckdb_columns() c
          WHERE c.database_name = 'temp' AND c.table_name = d.delivered
            AND EXISTS (FROM gloss.column n WHERE n.kind = 'table' AND [n.schema_name, n.part, n.object_name] = d.target AND n.column_name = c.column_name)) AS shared,
         (SELECT coalesce(list(n.column_name), []) FROM gloss.column n WHERE n.kind = 'table' AND [n.schema_name, n.part, n.object_name] = d.target) AS has
  FROM _gloss_build d)
SELECT 'build' AS kind, schema_name, part, object_name, unnest(list_filter(list_concat(
  -- a source's table takes a column its delivery brings for the first time
  CASE WHEN there THEN list_transform(coalesce(added, []), lambda a: 'ALTER TABLE ' || t || ' ' || a) ELSE [] END, [
  -- Drift between a delivery and the table it fills stops the load and leaves the table: the engine would
  -- round a value into the column's type without a word, and would take a key the table no longer has for a
  -- new column, so that no row matches.
  CASE WHEN there AND delivery <> 'append' AND len(list_filter(coalesce(key, []), lambda k: NOT list_contains(has, k))) > 0 THEN
       'SELECT error(' || gloss.lit('the stated key is not in the table: ' || t || ' has no column ' || list_transform(list_filter(coalesce(key, []), lambda k: NOT list_contains(has, k)), lambda k: gloss.ident(k)).list_aggr('string_agg', ', ')
            || '. A column was renamed or dropped: state the key the table has, or name the column in the build view as the table does') || ')' END,
  CASE WHEN there AND len(shared) > 0 THEN
       'SELECT error(' || gloss.lit('a delivered value does not fit the type of its column in ' || t || ', in one of: ')
       || ' || (SELECT string_agg(column_name || '' '' || column_type, '', '') FROM (DESCRIBE ' || t || ') WHERE list_contains(' || gloss.lit(shared::VARCHAR) || '::VARCHAR[], column_name))'
       || ' || ''. The delivery has: '' || (SELECT string_agg(column_name || '' '' || data_type, '', '') FROM duckdb_columns() WHERE database_name = ''temp'' AND table_name = ' || gloss.lit(delivered) || '))'
       || ' FROM (SELECT 1 FROM ' || delivered || ' s LEFT JOIN (FROM ' || t || ' LIMIT 1) t ON true WHERE '
       || list_transform(shared, lambda c: 'TRY(cast_to_type(s.' || gloss.ident(c) || ', t.' || gloss.ident(c) || ')) IS DISTINCT FROM s.' || gloss.ident(c)).list_aggr('string_agg', ' OR ')
       || ' LIMIT 1)' END,
  -- DuckDB documents that MERGE refuses to change one row twice; the DuckLake build pinned here (08089b16dc on
  -- 2.0.1) lets one delivered row win instead. Until the pin refuses it again, this statement does, on the first
  -- delivery as on every later one: two delivered rows cannot both stand for one row.
  CASE WHEN delivery <> 'append' AND key IS NOT NULL THEN
       'SELECT error(' || gloss.lit('MERGE INTO command cannot affect the same target row more than once: the delivery repeats its key. The keys that repeat: FROM gloss.key_repeats('''
            || v || ''', ' || CASE WHEN len(key) = 1 THEN gloss.ident(key[1]) ELSE '(' || list_transform(key, lambda k: gloss.ident(k)).list_aggr('string_agg', ', ') || ')' END || ')')
       || ') FROM (SELECT 1 FROM ' || delivered || ' GROUP BY '
       || list_transform(key, lambda k: gloss.ident(k)).list_aggr('string_agg', ', ') || ' HAVING count(*) > 1 LIMIT 1)' END,
  CASE WHEN delivery NOT IN ('full', 'patch', 'append') THEN 'SELECT error(''a delivery is full, patch or append; stated is '' || ' || gloss.lit(delivery) || ')'
       WHEN NOT there THEN 'CREATE TABLE ' || t || ' AS FROM ' || delivered
       WHEN delivery = 'append' THEN 'INSERT INTO ' || t || ' BY NAME FROM ' || delivered
       WHEN key IS NULL THEN 'SELECT error(''no key is stated on '' || ' || gloss.lit(v) || ' || '': its table cannot be re-imported'')'
       ELSE 'MERGE INTO ' || t || ' t USING ' || delivered || ' s ON ' || match
            -- a table of its key alone has nothing to update
            || CASE WHEN len(coalesce(others, [])) = 0 THEN '' ELSE
               ' WHEN MATCHED AND (' || list_transform(others, lambda c: 't.' || gloss.ident(c) || ' IS DISTINCT FROM s.' || gloss.ident(c)).list_aggr('string_agg', ' OR ')
            || ') THEN UPDATE SET ' || list_transform(others, lambda c: gloss.ident(c) || ' = s.' || gloss.ident(c)).list_aggr('string_agg', ', ') END
            || ' WHEN NOT MATCHED THEN INSERT BY NAME' END,
  CASE WHEN there AND delivery = 'full' THEN 'MERGE INTO ' || t || ' t USING ' || delivered || ' s ON ' || match || ' WHEN NOT MATCHED BY SOURCE THEN DELETE' END,
  'INSERT INTO ' || gloss.sql_name(schema_name, '_gloss', 'result') || ' VALUES (''build'', ' || gloss.lit(part) || ', ' || gloss.lit(object_name)
     || ', '''', ''rows'', (SELECT count(*) FROM ' || delivered || '), NULL, getvariable(''base''))']), lambda x: x IS NOT NULL)) AS run
FROM b;
