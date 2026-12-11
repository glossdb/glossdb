-- Generates the statements that bring one due table up to date from what its view delivered: a column that
-- is new is added, then the rows are merged by the key (`full`, `patch`) or inserted (`append`). Only `full` removes
-- the rows its delivery does not hold.
WITH b AS (
  SELECT d.*, gloss._lib.sql_name(schema_name, part, object_name) AS v, gloss._lib.sql_name(target[1], target[2], target[3]) AS t,
         EXISTS (FROM gloss.objects o WHERE [o.schema_name, o.part, o.object_name] = d.target) AS there,
         -- an empty part of a key is a value: such a row is matched, not added again at each delivery
         list_transform(key, lambda k: 't.' || gloss._lib.ident(k) || ' IS NOT DISTINCT FROM s.' || gloss._lib.ident(k)).list_aggr('string_agg', ' AND ') AS match,
         -- the delivery's columns beside the key, and those of them the table does not have yet
         (SELECT list(c.column_name ORDER BY c.column_index) FROM duckdb_columns() c
          WHERE c.database_name = 'temp' AND c.table_name = d.delivered AND NOT list_contains(coalesce(d.key, []), c.column_name)) AS others,
         (SELECT list('ADD COLUMN ' || gloss._lib.ident(c.column_name) || ' ' || c.data_type ORDER BY c.column_index) FROM duckdb_columns() c
          WHERE c.database_name = 'temp' AND c.table_name = d.delivered
            AND NOT EXISTS (FROM gloss.columns n WHERE n.kind = 'table' AND [n.schema_name, n.part, n.object_name] = d.target AND n.column_name = c.column_name)) AS added,
         -- the delivery's columns the table has already, and the parts of the stated key the table does not have
         (SELECT list(c.column_name ORDER BY c.column_index) FROM duckdb_columns() c
          WHERE c.database_name = 'temp' AND c.table_name = d.delivered
            AND EXISTS (FROM gloss.columns n WHERE n.kind = 'table' AND [n.schema_name, n.part, n.object_name] = d.target AND n.column_name = c.column_name)) AS shared,
         (SELECT coalesce(list(n.column_name), []) FROM gloss.columns n WHERE n.kind = 'table' AND [n.schema_name, n.part, n.object_name] = d.target) AS has
  FROM _gloss_build d WHERE d.delivered = getvariable('delivered'))
SELECT 'build' AS kind, schema_name, part, object_name, unnest(list_filter(list_concat(
  -- a source's table takes a column its delivery brings for the first time
  CASE WHEN there THEN list_transform(coalesce(added, []), lambda a: 'ALTER TABLE ' || t || ' ' || a) ELSE [] END, [
  -- Drift between a delivery and the table it fills stops the load and leaves the table: the engine would
  -- round a value into the column's type without a word, and would take a key the table no longer has for a
  -- new column, so that no row matches.
  CASE WHEN there AND delivery <> 'append' AND len(list_filter(coalesce(key, []), lambda k: NOT list_contains(has, k))) > 0 THEN
       'SELECT error(' || gloss._lib.lit('the stated key is not in the table: ' || t || ' has no column ' || list_transform(list_filter(coalesce(key, []), lambda k: NOT list_contains(has, k)), lambda k: gloss._lib.ident(k)).list_aggr('string_agg', ', ')
            || '. A column was renamed or dropped: state the key the table has, or name the column in the build view as the table does') || ')' END,
  CASE WHEN there AND len(shared) > 0 THEN
       'SELECT error(' || gloss._lib.lit('a delivered value does not fit the type of its column in ' || t || ', in one of: ')
       || ' || (SELECT string_agg(column_name || '' '' || column_type, '', '') FROM (DESCRIBE ' || t || ') WHERE list_contains(' || gloss._lib.lit(shared::VARCHAR) || '::VARCHAR[], column_name))'
       || ' || ''. The delivery has: '' || (SELECT string_agg(column_name || '' '' || data_type, '', '') FROM duckdb_columns() WHERE database_name = ''temp'' AND table_name = ' || gloss._lib.lit(delivered) || '))'
       || ' FROM (SELECT 1 FROM ' || delivered || ' s LEFT JOIN (FROM ' || t || ' LIMIT 1) t ON true WHERE '
       || list_transform(shared, lambda c: 'TRY(cast_to_type(s.' || gloss._lib.ident(c) || ', t.' || gloss._lib.ident(c) || ')) IS DISTINCT FROM s.' || gloss._lib.ident(c)).list_aggr('string_agg', ' OR ')
       || ' LIMIT 1)' END,
  -- DuckDB documents that MERGE refuses to change one row twice; the DuckLake build pinned here (08089b16dc on
  -- 2.0.1) lets one delivered row win instead. Until the pin refuses it again, this statement does, on the first
  -- delivery as on every later one: two delivered rows cannot both stand for one row.
  CASE WHEN delivery <> 'append' AND key IS NOT NULL THEN
       'SELECT error(' || gloss._lib.lit('MERGE INTO command cannot affect the same target row more than once: the delivery repeats its key. The keys that repeat: FROM gloss.key_repeats('''
            || v || ''', ' || CASE WHEN len(key) = 1 THEN gloss._lib.ident(key[1]) ELSE '(' || list_transform(key, lambda k: gloss._lib.ident(k)).list_aggr('string_agg', ', ') || ')' END || ')')
       || ') FROM (SELECT 1 FROM ' || delivered || ' GROUP BY '
       || list_transform(key, lambda k: gloss._lib.ident(k)).list_aggr('string_agg', ', ') || ' HAVING count(*) > 1 LIMIT 1)' END,
  CASE WHEN delivery NOT IN ('full', 'patch', 'append') THEN 'SELECT error(''a delivery is full, patch or append; stated is '' || ' || gloss._lib.lit(delivery) || ')'
       WHEN NOT there THEN 'CREATE TABLE ' || t || ' AS FROM ' || delivered
       WHEN delivery = 'append' THEN 'INSERT INTO ' || t || ' BY NAME FROM ' || delivered
       WHEN key IS NULL THEN 'SELECT error(''no key is stated on '' || ' || gloss._lib.lit(v) || ' || '': its table cannot be re-imported'')'
       ELSE 'MERGE INTO ' || t || ' t USING ' || delivered || ' s ON ' || match
            -- a table of its key alone has nothing to update
            || CASE WHEN len(coalesce(others, [])) = 0 THEN '' ELSE
               ' WHEN MATCHED AND (' || list_transform(others, lambda c: 't.' || gloss._lib.ident(c) || ' IS DISTINCT FROM s.' || gloss._lib.ident(c)).list_aggr('string_agg', ' OR ')
            || ') THEN UPDATE SET ' || list_transform(others, lambda c: gloss._lib.ident(c) || ' = s.' || gloss._lib.ident(c)).list_aggr('string_agg', ', ') END
            || ' WHEN NOT MATCHED THEN INSERT BY NAME' END,
  CASE WHEN there AND delivery = 'full' THEN 'MERGE INTO ' || t || ' t USING ' || delivered || ' s ON ' || match || ' WHEN NOT MATCHED BY SOURCE THEN DELETE' END,
  'INSERT INTO ' || gloss._lib.sql_name(schema_name, '_gloss', 'result') || ' VALUES (''build'', ' || gloss._lib.lit(part) || ', ' || gloss._lib.lit(object_name)
     || ', '''', ''rows'', (SELECT count(*) FROM ' || delivered || '), NULL, getvariable(''base''))',
  -- the lines the reader left out of this delivery, kept with the outcome of the load: only where a read on this
  -- connection stored rejects, and then what stands there is this delivery's (emptied before the read)
  CASE WHEN (SELECT count(*) FROM duckdb_tables() WHERE database_name = 'temp' AND table_name IN ('reject_errors', 'reject_scans')) = 2 THEN
       'INSERT INTO ' || gloss._lib.sql_name(schema_name, '_gloss', 'rejected') || ' SELECT ' || gloss._lib.lit(part) || ', ' || gloss._lib.lit(object_name)
       || ', c.file_path, e.line::BIGINT, e.column_name, e.error_type::VARCHAR, e.csv_line, e.error_message, getvariable(''base'')'
       || ' FROM temp.reject_errors e JOIN temp.reject_scans c USING (scan_id, file_id) ORDER BY c.file_path, e.line' END]), lambda x: x IS NOT NULL)) AS run
FROM b;
