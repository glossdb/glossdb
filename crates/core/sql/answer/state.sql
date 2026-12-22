-- Generates the reads that give a call its answer. What runs follows from what the call changed (_gloss_touched,
-- read again after the server's work, so the tables a load filled and the row views written are among it):
-- rows of a table changed: its rows, the rows that break each stated filter, the table checks that read it, and each
-- output above it read to the end; a table was loaded: every check of its schema; a view was replaced: its filters and the table checks that read it;
-- a table check was created or replaced: that check; another view was defined: no data, only whether the engine still
-- accepts it and the views above it; a filter or a key was stated: the row view the server wrote for it;
-- a table or view was defined (a comment is a definition) or a schema's comment written: what its contract does
-- not state yet; anything else stated, a question asked or decided: nothing.
WITH o AS (FROM _gloss_touched WHERE part <> '_gloss'),
-- the row views of what has a filter or a key stated: without one a row view marks no row
row_view AS (SELECT v.schema_name, v.object_name, v.object_id
             FROM (SELECT schema_name, object_name, object_id FROM gloss.objects
                   WHERE kind = 'view' AND part = '_rows' AND schema_name IN (FROM _gloss_schema)) v
             WHERE EXISTS (FROM _gloss_key k WHERE (k.schema_name, k.object_name) = (v.schema_name, v.object_name))
                OR EXISTS (FROM _gloss_fact f WHERE (f.schema_name, f.part, f.object_name) = (v.schema_name, '', v.object_name) AND f.column_name <> ''
                           AND f.measured))
-- the table checks in one read through the server's function, as `gloss.checks` reads them: they run side by side, and their
-- results are kept for the reads that follow
SELECT 'checks' AS list, '' AS name,
       'SELECT name, found.rows_found AS value, found.error FROM (SELECT name, gloss_check(schema_name, object_name, (SELECT id::BIGINT FROM lake.current_snapshot())) AS found FROM (VALUES '
       || string_agg('(' || gloss._lib.lit(concat_ws('.', r.schema_name, r.part, r.object_name)) || ', ' || gloss._lib.lit(r.schema_name) || ', ' || gloss._lib.lit(r.object_name) || ')', ', ')
       || ') c(name, schema_name, object_name)) ORDER BY name' AS run
FROM (SELECT schema_name, part, object_name FROM _gloss_reached r
      WHERE r.kind = 'view' AND r.part = '_checks' AND (r.by_rows OR r.object_id IN (SELECT object_id FROM o WHERE defined))
      -- a load reports all table checks of its schema, even when no rows changed
      UNION SELECT schema_name, part, object_name FROM gloss._lib.check_views
            WHERE schema_name IN (SELECT schema_name FROM _gloss_due)) r
ANTI JOIN _gloss_delivery USING (schema_name, part, object_name)
HAVING count(*) > 0
UNION ALL
-- A delivery check has already run. Return only the results recorded by this call.
SELECT 'checks', schema_name,
       'SELECT concat_ws(''.'', schema_name, part, object_name) AS name, value::BIGINT AS value, error FROM gloss._lib.rows('
       || gloss._lib.lit(schema_name) || ', ''result'') WHERE kind = ''check'' AND snapshot_id > getvariable(''since'') ORDER BY name'
FROM _gloss_delivery WHERE schema_name IN (SELECT schema_name FROM _gloss_due) GROUP BY schema_name
UNION ALL
-- each table whose rows changed: its rows, and the filters stated on it. And each output above such a table, read
-- with every column, so that a value the engine cannot compute from the new rows shows as that output's error.
SELECT 'tables', concat_ws('.', o.schema_name, o.object_name),
       'SELECT ''rows'' AS measure, count(*)' || CASE WHEN o.kind = 'view' THEN ' FILTER (WHERE hash(_gloss_t) IS NOT NULL)' ELSE '' END || ' AS value FROM '
       || gloss._lib.sql_name(o.schema_name, '', o.object_name) || ' _gloss_t UNION ALL SELECT ''rules_defined'', '
       || (SELECT count(*) FROM _gloss_fact f WHERE (f.schema_name, f.part, f.object_name) = (o.schema_name, '', o.object_name) AND f.column_name <> ''
             AND f.measured)
       || ' + ' || (SELECT count(*) FROM _gloss_key k WHERE (k.schema_name, k.object_name) = (o.schema_name, o.object_name))
FROM (SELECT schema_name, object_name, kind FROM o WHERE part = '' AND kind = 'table' AND rows_changed
      UNION SELECT schema_name, object_name, kind FROM _gloss_reached
            WHERE by_rows AND part = '' AND kind = 'view' AND EXISTS (FROM o WHERE part = '' AND kind = 'table' AND rows_changed)) o
UNION ALL
-- the rows that break each stated filter, and whether the filter leaves them out of an output: of a table whose rows changed, of a table with a relationship to one,
-- and where the server wrote the row view after this call
SELECT 'rules_violated', concat_ws('.', r.schema_name, r.object_name),
       'SELECT measure, count(*) AS value, bool_or(list_contains(left_out, measure)) AS leaves_out FROM (SELECT unnest(violations) AS measure, left_out FROM ' || gloss._lib.sql_name(r.schema_name, '_rows', r.object_name) || ') GROUP BY 1 ORDER BY 1'
FROM row_view r
WHERE EXISTS (FROM o WHERE o.rows_changed AND (o.schema_name, o.part, o.object_name) = (r.schema_name, '', r.object_name))
   OR r.object_id IN (SELECT object_id FROM o WHERE defined)
   OR r.object_id IN (SELECT object_id FROM _gloss_reached WHERE by_rows)
UNION ALL
-- each table the server filled, because a load was asked for or its view came: what DuckLake's change feed holds between the call and now.
-- Rows that came, went and changed, the columns of the changed rows, and the read that sets what came against what stood.
-- Where the table has a stated key, a removed row and an added row with the same key are one changed row: a `full`
-- delivery replaces a row that differs, and DuckLake's change feed holds that as a delete and an insert. A key that
-- several removed or several added rows share pairs none of them. Without a stated key a row that differs is one
-- removed and one added row.
SELECT 'load_changed', concat_ws('.', t.schema_name, t.object_name),
       'WITH c AS (FROM ducklake_table_changes(''lake'', ' || gloss._lib.lit(t.schema_name) || ', ' || gloss._lib.lit(t.object_name) || ', ' || (getvariable('since') + 1) || ', ' || getvariable('base') || ')), '
       || 'x AS (SELECT *, ' || coalesce('change_type IN (''insert'', ''delete'') AND count(*) OVER (PARTITION BY change_type, ' || k.cols || ') = 1 AND count(*) FILTER (change_type IN (''insert'', ''delete'')) OVER (PARTITION BY ' || k.cols || ') = 2', 'false') || ' AS _gloss_pair FROM c), '
       -- one name for both rows of a pair: the key; for the two images of an update: the row
       || 'y AS (SELECT *, ' || coalesce('CASE WHEN _gloss_pair THEN ''k'' || row(' || k.cols || ')::VARCHAR ELSE rowid || '':'' || snapshot_id END', 'rowid || '':'' || snapshot_id') || ' AS _gloss_id FROM x), '
       || 'p AS (FROM (SELECT _gloss_id, COLUMNS(* EXCLUDE (rowid, snapshot_id, change_type, _gloss_pair, _gloss_id))::VARCHAR FROM y WHERE change_type = ''update_preimage'' OR (change_type = ''delete'' AND _gloss_pair)) UNPIVOT INCLUDE NULLS (v FOR col IN (COLUMNS(* EXCLUDE (_gloss_id))))), '
       || 'q AS (FROM (SELECT _gloss_id, COLUMNS(* EXCLUDE (rowid, snapshot_id, change_type, _gloss_pair, _gloss_id))::VARCHAR FROM y WHERE change_type = ''update_postimage'' OR (change_type = ''insert'' AND _gloss_pair)) UNPIVOT INCLUDE NULLS (v FOR col IN (COLUMNS(* EXCLUDE (_gloss_id))))) '
       || 'SELECT CASE WHEN change_type = ''update_postimage'' OR (change_type = ''insert'' AND _gloss_pair) THEN ''rows_changed'' WHEN change_type = ''insert'' THEN ''rows_added'' ELSE ''rows_removed'' END AS measure, count(*) AS value, NULL AS note FROM y WHERE change_type <> ''update_preimage'' AND NOT (change_type = ''delete'' AND _gloss_pair) GROUP BY 1 '
       || 'UNION ALL SELECT ''column'', count(*), col FROM p JOIN q USING (_gloss_id, col) WHERE p.v IS DISTINCT FROM q.v GROUP BY col '
       -- the lines the load's reader left out of the files of this table, stored by the build after this call began
       || coalesce((SELECT 'UNION ALL SELECT ''rows_rejected'', count(*), NULL FROM ' || gloss._lib.sql_name(t.schema_name, '_gloss', 'rejected')
                           || ' WHERE built_snapshot_id > ' || getvariable('since') || ' AND (part, object_name) = (' || gloss._lib.lit(v.part) || ', ' || gloss._lib.lit(v.object_name) || ') '
                    FROM _gloss_due v WHERE v.target = [t.schema_name, '', t.object_name] LIMIT 1), '')
       || 'UNION ALL SELECT ''query'', 0, ' || gloss._lib.lit('FROM gloss.load_change(' || gloss._lib.lit(t.schema_name) || ', ' || gloss._lib.lit(t.object_name) || ', ' || (getvariable('since') + 1) || ', ' || getvariable('base') || ')')
FROM gloss.objects t
LEFT JOIN (SELECT schema_name, object_name, list_transform(list_sort(key), lambda c: gloss._lib.ident(c)).list_aggr('string_agg', ', ') AS cols, key FROM _gloss_key WHERE len(key) > 0) k
  ON (k.schema_name, k.object_name) = (t.schema_name, t.object_name)
  AND list_has_all((SELECT list(c.column_name) FROM gloss.columns c WHERE (c.schema_name, c.part, c.object_name) = (t.schema_name, '', t.object_name)), k.key)
WHERE t.kind = 'table' AND [t.schema_name, t.part, t.object_name] IN (SELECT target FROM _gloss_due)
UNION ALL
-- a fact on something the call defined (a comment is a definition), or on a schema whose comment it wrote, whose property
-- or value the vocabulary does not know
SELECT 'metadata_invalid', o.schema_name,
       'SELECT concat_ws(''.'', schema_name, nullif(part, ''''), nullif(object_name, '''')) AS "object", concat_ws(''.'', nullif(column_name, ''''), property) || '': '' || problem AS measure, 1 AS value FROM _gloss_fact'
       || ' WHERE problem IS NOT NULL AND schema_name = ' || gloss._lib.lit(o.schema_name) || ' AND list_contains([' || string_agg(DISTINCT '[' || gloss._lib.lit(o.part) || ', ' || gloss._lib.lit(o.object_name) || ']', ', ') || '], [part, object_name]) ORDER BY 1, 2'
FROM (SELECT schema_name, part, object_name FROM o WHERE defined
      UNION ALL SELECT schema_name, '', '' FROM _gloss_touched WHERE (part, object_name) = ('_gloss', 'schema_comment') AND rows_changed) o
GROUP BY o.schema_name
UNION ALL
-- what the contract does not state yet (gloss._lib.not_stated) about a table or view the call defined, and about a
-- schema whose comment it wrote: the terms of the table or view itself, and those of its columns, the columns with
-- the same terms as one entry
SELECT 'not_stated', o.schema_name,
       'SELECT concat_ws(''.'', schema_name, nullif(object_name, '''')) AS "object", list(column_name ORDER BY column_name) FILTER (column_name <> '''') AS "columns", terms'
       || ' FROM (SELECT schema_name, object_name, column_name, list(property ORDER BY property) AS terms FROM gloss._lib.not_stated(' || gloss._lib.lit(o.schema_name)
       || ', (SELECT list(f) FROM _gloss_fact f WHERE f.schema_name = ' || gloss._lib.lit(o.schema_name) || ')) WHERE list_contains([' || string_agg(DISTINCT gloss._lib.lit(o.object_name), ', ') || '], object_name) GROUP BY ALL)'
       || ' GROUP BY schema_name, object_name, column_name = '''', terms ORDER BY 1, "columns" IS NOT NULL, "columns"'
FROM (SELECT schema_name, object_name FROM o WHERE defined AND part = ''
      UNION ALL SELECT schema_name, '' FROM _gloss_touched WHERE (part, object_name) = ('_gloss', 'schema_comment') AND rows_changed) o
GROUP BY o.schema_name
UNION ALL
-- a view the call defined, or one above something it defined, that the engine no longer accepts: such a view has no
-- columns in the server's model. The engine's own words are asked for it; no row is read.
SELECT 'views_broken', concat_ws('.', v.schema_name, nullif(v.part, ''), v.object_name),
       'SELECT ''accepted'' AS measure, count(*) AS value FROM (DESCRIBE FROM ' || gloss._lib.sql_name(v.schema_name, v.part, v.object_name) || ')'
FROM _gloss_reached v WHERE v.kind = 'view' AND v.by_definition AND v.thing NOT IN (SELECT thing FROM gloss_model.column)
ORDER BY 1, 2;
