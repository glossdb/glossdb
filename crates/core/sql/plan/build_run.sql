-- Generates the statements that bring one due table up to date from what its view delivered. A column that is new
-- is added. Then, by what a delivery is:
-- `full`: the delivery is the table, so it has every column the table has. The rows that stand beyond what the delivery holds of them go, the delivery's rows
-- beyond what stands come: whole rows are compared, a row that is there twice counts twice, and no key is read. A key
-- that repeats is a rule the row view marks, not something that stops a load.
-- `patch`: the rows are merged by the table's key. Without a key, or where the delivery repeats it, a patch cannot say
-- which row it changes: that is the load's outcome. A column of the key is not added: no row that stands has a value
-- for it, so none would match, and the engine's error on the `MERGE` names the table and the column.
-- `append`: the rows are inserted.
WITH b AS (
  SELECT d.*, gloss._lib.sql_name(schema_name, part, object_name) AS v, gloss._lib.sql_name(target[1], target[2], target[3]) AS t,
         EXISTS (FROM gloss._lib.tables o WHERE [o.schema_name, o.part, o.object_name] = d.target) AS there,
         -- an empty part of a key is a value: such a row is matched, not added again at each delivery
         list_transform(key, lambda k: gloss._lib.ident(target[3]) || '.' || gloss._lib.ident(k) || ' IS NOT DISTINCT FROM _gloss_in.' || gloss._lib.ident(k)).list_aggr('string_agg', ' AND ') AS match,
         -- the delivery's columns beside the key, and those of them the table does not have yet
         (SELECT list(c.column_name ORDER BY c.column_index) FROM duckdb_columns() c
          WHERE c.database_name = 'temp' AND c.table_name = d.delivered AND NOT list_contains(list_transform(coalesce(d.key, []), lambda k: lower(k)), lower(c.column_name))) AS others,
         (SELECT list('ADD COLUMN ' || gloss._lib.ident(c.column_name) || ' ' || c.data_type ORDER BY c.column_index) FROM duckdb_columns() c
          WHERE c.database_name = 'temp' AND c.table_name = d.delivered
            AND (d.delivery <> 'patch' OR NOT list_contains(list_transform(coalesce(d.key, []), lambda k: lower(k)), lower(c.column_name)))
            AND NOT EXISTS (FROM gloss.columns n WHERE n.kind = 'table' AND [n.schema_name, n.part, n.object_name] = d.target AND n.column_name = c.column_name)) AS added,
         -- the delivery's columns the table has already
         (SELECT list(c.column_name ORDER BY c.column_index) FROM duckdb_columns() c
          WHERE c.database_name = 'temp' AND c.table_name = d.delivered
            AND EXISTS (FROM gloss.columns n WHERE n.kind = 'table' AND [n.schema_name, n.part, n.object_name] = d.target AND n.column_name = c.column_name)) AS shared,
         -- the table's columns the delivery does not have
         (SELECT list(n.column_name ORDER BY n.column_order) FROM gloss.columns n
          WHERE n.kind = 'table' AND [n.schema_name, n.part, n.object_name] = d.target
            AND NOT EXISTS (FROM duckdb_columns() c WHERE c.database_name = 'temp' AND c.table_name = d.delivered AND lower(c.column_name) = lower(n.column_name))) AS missing,
         -- every column of the delivery, and the delivery with each in the type its column of the table has
         (SELECT list(c.column_name ORDER BY c.column_index) FROM duckdb_columns() c WHERE c.database_name = 'temp' AND c.table_name = d.delivered) AS every,
         (SELECT '(SELECT ' || string_agg('cast_to_type(s.' || gloss._lib.ident(c.column_name) || ', t.' || gloss._lib.ident(c.column_name) || ') AS ' || gloss._lib.ident(c.column_name), ', ' ORDER BY c.column_index)
                 || ' FROM ' || d.delivered || ' s LEFT JOIN (FROM ' || gloss._lib.sql_name(d.target[1], d.target[2], d.target[3]) || ' LIMIT 1) t ON true)'
          FROM duckdb_columns() c WHERE c.database_name = 'temp' AND c.table_name = d.delivered) AS typed
  FROM _gloss_build d WHERE d.delivered = getvariable('delivered'))
SELECT unnest(list_filter(list_concat(
  -- a source's table takes a column its delivery brings for the first time
  CASE WHEN there THEN list_transform(coalesce(added, []), lambda a: 'ALTER TABLE ' || t || ' ' || a) ELSE [] END, [
  -- A value that does not fit its column stops the load and leaves the table: the engine would round it into the
  -- column's type without a word.
  CASE WHEN there AND len(shared) > 0 THEN
       'SELECT error(' || gloss._lib.lit('A value in the delivery cannot be converted to the type of its column in ' || t || ' without changing the value. Columns of the table: ')
       || ' || (SELECT string_agg(column_name || '' '' || column_type, '', '') FROM (DESCRIBE ' || t || ') WHERE list_contains(' || gloss._lib.lit(shared::VARCHAR) || '::VARCHAR[], column_name))'
       || ' || ''. Columns of the delivery: '' || (SELECT string_agg(column_name || '' '' || data_type, '', '') FROM duckdb_columns() WHERE database_name = ''temp'' AND table_name = ' || gloss._lib.lit(delivered) || '))'
       || ' FROM (SELECT 1 FROM ' || delivered || ' s LEFT JOIN (FROM ' || t || ' LIMIT 1) t ON true WHERE '
       || list_transform(shared, lambda c: 'TRY(cast_to_type(s.' || gloss._lib.ident(c) || ', t.' || gloss._lib.ident(c) || ')) IS DISTINCT FROM s.' || gloss._lib.ident(c)).list_aggr('string_agg', ' OR ')
       || ' LIMIT 1)' END,
  -- A `full` delivery is the whole table. Without a column the table has, the rows that stay would keep that
  -- column's values of the delivery before, and nothing would say so: that stops the load and leaves the table.
  CASE WHEN there AND delivery = 'full' AND len(missing) > 0 THEN
       'SELECT error(' || gloss._lib.lit('The delivery has no column ' || list_transform(missing, lambda c: gloss._lib.ident(c)).list_aggr('string_agg', ', ')
            || ', which ' || t || ' has. A full delivery replaces the table: the table is unchanged. If the column is no longer delivered, select NULL for it in '
            || v || ' or drop it from the table, and load again.') || ')' END,
  -- DuckDB documents that MERGE refuses to change one row twice; the DuckLake build pinned here (08089b16dc on
  -- 2.0.1) lets one delivered row win instead. Until the pin refuses it again, this statement does: two rows of a
  -- patch cannot both stand for one row.
  CASE WHEN there AND delivery = 'patch' AND key IS NOT NULL THEN
       'SELECT error(' || gloss._lib.lit('MERGE INTO command cannot affect the same target row more than once: the delivery contains a key more than once. List the repeated keys with: FROM gloss.key_repeats('''
            || v || ''', ' || CASE WHEN len(key) = 1 THEN gloss._lib.ident(key[1]) ELSE '(' || list_transform(key, lambda k: gloss._lib.ident(k)).list_aggr('string_agg', ', ') || ')' END || ')')
       || ') FROM (SELECT 1 FROM ' || delivered || ' GROUP BY '
       || list_transform(key, lambda k: gloss._lib.ident(k)).list_aggr('string_agg', ', ') || ' HAVING count(*) > 1 LIMIT 1)' END,
  CASE WHEN delivery NOT IN ('full', 'patch', 'append') THEN 'SELECT error(''The delivery mode must be full, patch or append. The metadata of the source says '' || ' || gloss._lib.lit(delivery) || ')'
       WHEN NOT there THEN 'CREATE TABLE ' || t || ' AS FROM ' || delivered
       WHEN delivery = 'append' THEN 'INSERT INTO ' || t || ' BY NAME FROM ' || delivered
       WHEN delivery = 'full' THEN
            'DELETE FROM ' || t || ' WHERE rowid IN (SELECT _gloss_t.rowid FROM (SELECT rowid, '
            || list_transform(every, lambda c: gloss._lib.ident(c)).list_aggr('string_agg', ', ') || ', row_number() OVER (PARTITION BY '
            || list_transform(every, lambda c: gloss._lib.ident(c)).list_aggr('string_agg', ', ') || ' ORDER BY rowid) AS _gloss_nth FROM ' || t || ') _gloss_t'
            || ' LEFT JOIN (SELECT *, count(*) AS _gloss_held FROM ' || typed || ' GROUP BY ALL) _gloss_in ON '
            || list_transform(every, lambda c: '_gloss_t.' || gloss._lib.ident(c) || ' IS NOT DISTINCT FROM _gloss_in.' || gloss._lib.ident(c)).list_aggr('string_agg', ' AND ')
            || ' WHERE _gloss_t._gloss_nth > coalesce(_gloss_in._gloss_held, 0))'
       WHEN key IS NULL THEN 'SELECT error(''No key is defined on '' || ' || gloss._lib.lit(t) || ' || '': a patch requires the key of the table to identify the rows it updates'')'
       ELSE 'MERGE INTO ' || t || ' USING ' || delivered || ' _gloss_in ON ' || match
            -- a table of its key alone has nothing to update
            || CASE WHEN len(coalesce(others, [])) = 0 THEN '' ELSE
               ' WHEN MATCHED AND (' || list_transform(others, lambda c: gloss._lib.ident(target[3]) || '.' || gloss._lib.ident(c) || ' IS DISTINCT FROM _gloss_in.' || gloss._lib.ident(c)).list_aggr('string_agg', ' OR ')
            || ') THEN UPDATE SET ' || list_transform(others, lambda c: gloss._lib.ident(c) || ' = _gloss_in.' || gloss._lib.ident(c)).list_aggr('string_agg', ', ') END
            || ' WHEN NOT MATCHED THEN INSERT BY NAME' END,
  CASE WHEN there AND delivery = 'full' THEN
       'INSERT INTO ' || t || ' BY NAME (FROM ' || typed || ' EXCEPT ALL SELECT ' || list_transform(every, lambda c: gloss._lib.ident(c)).list_aggr('string_agg', ', ') || ' FROM ' || t || ')' END,
  'INSERT INTO ' || gloss._lib.sql_name(schema_name, '_gloss', 'result') || ' VALUES (''build'', ' || gloss._lib.lit(part) || ', ' || gloss._lib.lit(object_name)
     || ', '''', ''rows'', (SELECT count(*) FROM ' || delivered || '), NULL, getvariable(''base''))',
  -- the lines the reader left out of this delivery, kept with the outcome of the load: only where a read on this
  -- connection stored rejects, and then what stands there is this delivery's (emptied before the read)
  CASE WHEN (SELECT count(*) FROM duckdb_tables() WHERE database_name = 'temp' AND table_name IN ('reject_errors', 'reject_scans')) = 2 THEN
       'INSERT INTO ' || gloss._lib.sql_name(schema_name, '_gloss', 'rejected') || ' SELECT ' || gloss._lib.lit(part) || ', ' || gloss._lib.lit(object_name)
       || ', c.file_path, e.line::BIGINT, e.column_name, e.error_type::VARCHAR, e.csv_line, e.error_message, getvariable(''base'')'
       || ' FROM temp.reject_errors e JOIN temp.reject_scans c USING (scan_id, file_id) ORDER BY c.file_path, e.line' END]), lambda x: x IS NOT NULL)) AS run
FROM b;
