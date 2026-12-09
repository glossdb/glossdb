-- Generates the reads that give a call its fresh result: for each table of a source it loaded, what the load changed; for each table and output it touched, its rows; for each check the call created or replaced, and
-- each check that names a table or view the call touched, the rows it finds; for each table or output view it touched, the rows that break
-- each stated filter, from its row view. What the call touched is DuckLake's record of its snapshot and of the
-- snapshots of the server's work after it: a load's tables are filled there.
WITH ids AS (
  SELECT unnest(e.value)::VARCHAR AS id, e.key IN ('tables_altered', 'views_altered') AS altered FROM (SELECT unnest(map_entries(changes)) AS e FROM lake.snapshots() WHERE snapshot_id >= getvariable('since'))
  WHERE e.key IN ('tables_inserted_into', 'tables_deleted_from', 'tables_altered', 'inlined_insert', 'inlined_delete', 'views_altered')),
-- the sources a load was asked for: an insert into `<source>._gloss.load` is in the snapshot's record like any other
loaded AS (SELECT l.schema_name FROM gloss.object l WHERE l.live AND (l.part, l.object_name) = ('_gloss', 'load') AND l.object_id::VARCHAR IN (SELECT id FROM ids)),
-- `defined`: what it is was changed, not only its rows: it came, or its columns, its text or a comment on it changed
o AS (SELECT o.*, o.snapshot_id >= getvariable('since') OR o.object_id::VARCHAR IN (SELECT id FROM ids WHERE altered) AS defined
      FROM gloss.object o WHERE o.live AND o.schema_name <> 'gloss' AND o.part <> '_gloss' AND (o.snapshot_id >= getvariable('since') OR o.object_id::VARCHAR IN (SELECT id FROM ids)
       -- a load touches its source's tables, also where the delivery changed no row
       OR (o.kind = 'table' AND o.part = '' AND o.schema_name IN (FROM loaded))))
SELECT 'checks' AS list, concat_ws('.', o.schema_name, nullif(o.part, ''), o.object_name) AS name,
       'SELECT ''rows'' AS measure, count(*) AS value FROM ' || gloss.sql_name(o.schema_name, o.part, o.object_name) AS run
FROM (SELECT schema_name, part, object_name FROM o
      UNION  -- and the views that name what the call touched
      SELECT e.schema_name, e.part, e.object_name FROM _gloss_edge e JOIN o ON (e.in_schema, e.in_part, e.in_object) = (o.schema_name, o.part, o.object_name)) o
WHERE EXISTS (FROM gloss.object_fact f WHERE f.property = 'check' AND f.column_name = '' AND (f.schema_name, f.part, f.object_name) = (o.schema_name, o.part, o.object_name))
UNION ALL
-- each table and output the call touched: its rows, read to the end, and the filters stated on it
SELECT 'tables', concat_ws('.', o.schema_name, o.object_name),
       -- a view is read with every column, so that a value the engine cannot compute shows; a table is counted
       'SELECT ''rows'' AS measure, count(*)' || CASE WHEN o.kind = 'view' THEN ' FILTER (WHERE hash(_gloss_t) IS NOT NULL)' ELSE '' END || ' AS value FROM '
       || gloss.sql_name(o.schema_name, '', o.object_name) || ' _gloss_t UNION ALL SELECT ''filters_stated'', '
       || (SELECT count(*) FROM gloss.object_fact f WHERE (f.schema_name, f.part, f.object_name) = (o.schema_name, '', o.object_name) AND f.column_name <> ''
             AND f.property IN ('required', 'allowed_values', 'minimum', 'maximum', 'pattern', 'references'))
       || ' + ' || (SELECT count(*) FROM _gloss_key k WHERE (k.schema_name, k.object_name) = (o.schema_name, o.object_name))
FROM o WHERE o.part = ''
UNION ALL
SELECT 'filters_broken', concat_ws('.', o.schema_name, o.object_name),
       'SELECT unnest(breaks) AS measure, count(*) AS value FROM ' || gloss.sql_name(o.schema_name, '_checks', o.object_name || '_checked') || ' GROUP BY 1 ORDER BY 1'
FROM (SELECT schema_name, object_name FROM o WHERE part = ''
      UNION  -- and the tables with a relationship to what the call touched
      SELECT e.schema_name, regexp_replace(e.object_name, '_checked$', '') FROM _gloss_edge e JOIN o ON (e.in_schema, e.in_part, e.in_object) = (o.schema_name, o.part, o.object_name)
      WHERE e.part = '_checks' AND e.object_name LIKE '%\_checked' ESCAPE '\') o
WHERE EXISTS (FROM gloss.object v WHERE v.live AND (v.schema_name, v.part, v.object_name) = (o.schema_name, '_checks', o.object_name || '_checked'))
UNION ALL
-- each table of a source the call asked a load for: what DuckLake's change feed holds between the call and now.
-- Rows that came, went and changed, the columns of the changed rows, and the read that sets what came against what stood.
SELECT 'load_changed', concat_ws('.', o.schema_name, o.object_name),
       'WITH c AS (FROM ducklake_table_changes(''lake'', ' || gloss.lit(o.schema_name) || ', ' || gloss.lit(o.object_name) || ', ' || getvariable('since') || ', ' || (SELECT id FROM lake.current_snapshot()) || ')), '
       || 'p AS (FROM (SELECT rowid AS _gloss_r, snapshot_id AS _gloss_s, COLUMNS(* EXCLUDE (rowid, snapshot_id, change_type))::VARCHAR FROM c WHERE change_type = ''update_preimage'') UNPIVOT INCLUDE NULLS (v FOR col IN (COLUMNS(* EXCLUDE (_gloss_r, _gloss_s))))), '
       || 'q AS (FROM (SELECT rowid AS _gloss_r, snapshot_id AS _gloss_s, COLUMNS(* EXCLUDE (rowid, snapshot_id, change_type))::VARCHAR FROM c WHERE change_type = ''update_postimage'') UNPIVOT INCLUDE NULLS (v FOR col IN (COLUMNS(* EXCLUDE (_gloss_r, _gloss_s))))) '
       || 'SELECT CASE change_type WHEN ''insert'' THEN ''rows_came'' WHEN ''delete'' THEN ''rows_went'' ELSE ''rows_changed'' END AS measure, count(*) AS value, NULL AS note FROM c WHERE change_type <> ''update_preimage'' GROUP BY 1 '
       || 'UNION ALL SELECT ''column'', count(*), col FROM p JOIN q USING (_gloss_r, _gloss_s, col) WHERE p.v IS DISTINCT FROM q.v GROUP BY col '
       || 'UNION ALL SELECT ''read'', 0, ' || gloss.lit('FROM gloss.load_change(' || gloss.lit(gloss.name(o.schema_name, o.object_name)) || ', ' || getvariable('since') || ', ' || (SELECT id FROM lake.current_snapshot()) || ')')
FROM o WHERE o.kind = 'table' AND o.part = '' AND o.schema_name IN (FROM loaded)
UNION ALL
-- a fact on something the call changed the definition of (a comment is one) whose property or value the vocabulary
-- does not know. Rows that came or went state no fact.
-- One read per source or contract, for all of its objects the call defined: the facts of a schema are read once.
SELECT 'facts_not_understood', o.schema_name,
       'SELECT concat_ws(''.'', schema_name, nullif(part, ''''), object_name) AS "on", concat_ws(''.'', nullif(column_name, ''''), property) || '': '' || problem AS measure, 1 AS value FROM gloss.fact(' || gloss.lit(o.schema_name)
       || ') WHERE problem IS NOT NULL AND list_contains([' || string_agg(DISTINCT '[' || gloss.lit(o.part) || ', ' || gloss.lit(o.object_name) || ']', ', ') || '], [part, object_name]) ORDER BY 1, 2'
FROM o WHERE o.defined GROUP BY o.schema_name
UNION ALL
-- every view that reads something the call changed the definition of, through any view between: does the engine
-- still accept it? Rows that came or went break no view. No row is read; only a view it no longer accepts is reported.
SELECT 'views_broken', concat_ws('.', r.schema_name, nullif(r.part, ''), r.object_name),
       'SELECT ''accepted'' AS measure, count(*) AS value FROM (DESCRIBE FROM ' || gloss.sql_name(r.schema_name, r.part, r.object_name) || ')'
FROM (SELECT DISTINCT r.schema_name, r.part, r.object_name FROM _gloss_reads r JOIN o ON o.defined AND (r.in_schema, r.in_part, r.in_object) = (o.schema_name, o.part, o.object_name)
      WHERE (r.schema_name, r.part, r.object_name) <> (r.in_schema, r.in_part, r.in_object)) r
ORDER BY 1, 2;
