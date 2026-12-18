-- Generates the reads that give a call its answer. What runs follows from what the call changed (_gloss_touched,
-- read again after the server's work, so the tables a load filled and the row views written are among it):
-- rows of a table changed: its rows, the rows that break each stated filter, the checks that read it, and each
-- output above it read to the end; a view was replaced: its filters and the checks that read it;
-- a check was created or replaced: that check; another view was defined: no data, only whether the engine still
-- accepts it and the views above it; a filter or a key was stated: the row view the server wrote for it;
-- anything else stated, a question asked or decided: nothing.
WITH o AS (FROM _gloss_touched WHERE part <> '_gloss'),
-- the row views of what has a filter or a key stated: without one a row view marks no row
row_view AS (SELECT v.schema_name, v.object_name, v.object_id
             FROM (SELECT schema_name, object_name, object_id FROM gloss.objects
                   WHERE kind = 'view' AND part = '_rows' AND schema_name IN (FROM _gloss_schema)) v
             WHERE EXISTS (FROM _gloss_key k WHERE (k.schema_name, k.object_name) = (v.schema_name, v.object_name))
                OR EXISTS (FROM _gloss_fact f WHERE (f.schema_name, f.part, f.object_name) = (v.schema_name, '', v.object_name) AND f.column_name <> ''
                           AND f.property IN ('required', 'allowed_values', 'minimum', 'maximum', 'pattern', 'references')))
SELECT 'checks' AS list, concat_ws('.', r.schema_name, nullif(r.part, ''), r.object_name) AS name,
       'SELECT ''rows'' AS measure, count(*) AS value FROM ' || gloss._lib.sql_name(r.schema_name, r.part, r.object_name) AS run
FROM _gloss_reached r
WHERE r.kind = 'view' AND r.part = '_checks' AND (r.by_rows OR r.object_id IN (SELECT object_id FROM o WHERE defined))
UNION ALL
-- each table whose rows changed: its rows, and the filters stated on it. And each output above such a table, read
-- with every column, so that a value the engine cannot compute from the new rows shows as that output's error.
SELECT 'tables', concat_ws('.', o.schema_name, o.object_name),
       'SELECT ''rows'' AS measure, count(*)' || CASE WHEN o.kind = 'view' THEN ' FILTER (WHERE hash(_gloss_t) IS NOT NULL)' ELSE '' END || ' AS value FROM '
       || gloss._lib.sql_name(o.schema_name, '', o.object_name) || ' _gloss_t UNION ALL SELECT ''filters_stated'', '
       || (SELECT count(*) FROM _gloss_fact f WHERE (f.schema_name, f.part, f.object_name) = (o.schema_name, '', o.object_name) AND f.column_name <> ''
             AND f.property IN ('required', 'allowed_values', 'minimum', 'maximum', 'pattern', 'references'))
       || ' + ' || (SELECT count(*) FROM _gloss_key k WHERE (k.schema_name, k.object_name) = (o.schema_name, o.object_name))
FROM (SELECT schema_name, object_name, kind FROM o WHERE part = '' AND kind = 'table' AND rows_changed
      UNION SELECT schema_name, object_name, kind FROM _gloss_reached
            WHERE by_rows AND part = '' AND kind = 'view' AND EXISTS (FROM o WHERE part = '' AND kind = 'table' AND rows_changed)) o
UNION ALL
-- the rows that break each stated filter, and whether the filter leaves them out of an output: of a table whose rows changed, of a table with a relationship to one,
-- and where the server wrote the row view after this call
SELECT 'filters_broken', concat_ws('.', r.schema_name, r.object_name),
       'SELECT measure, count(*) AS value, bool_or(list_contains(left_out, measure)) AS leaves_out FROM (SELECT unnest(breaks) AS measure, left_out FROM ' || gloss._lib.sql_name(r.schema_name, '_rows', r.object_name) || ') GROUP BY 1 ORDER BY 1'
FROM row_view r
WHERE EXISTS (FROM o WHERE o.rows_changed AND (o.schema_name, o.part, o.object_name) = (r.schema_name, '', r.object_name))
   OR r.object_id IN (SELECT object_id FROM o WHERE defined)
   OR r.object_id IN (SELECT object_id FROM _gloss_reached WHERE by_rows)
UNION ALL
-- each table the server filled, because a load was asked for or its view came: what DuckLake's change feed holds between the call and now.
-- Rows that came, went and changed, the columns of the changed rows, and the read that sets what came against what stood.
-- A full delivery changes no row: one that differs went and came. No row at all where its load was stopped after this call.
SELECT 'load_changed', concat_ws('.', t.schema_name, t.object_name),
       'FROM (WITH c AS (FROM ducklake_table_changes(''lake'', ' || gloss._lib.lit(t.schema_name) || ', ' || gloss._lib.lit(t.object_name) || ', ' || (getvariable('since') + 1) || ', ' || getvariable('base') || ')), '
       || 'p AS (FROM (SELECT rowid AS _gloss_r, snapshot_id AS _gloss_s, COLUMNS(* EXCLUDE (rowid, snapshot_id, change_type))::VARCHAR FROM c WHERE change_type = ''update_preimage'') UNPIVOT INCLUDE NULLS (v FOR col IN (COLUMNS(* EXCLUDE (_gloss_r, _gloss_s))))), '
       || 'q AS (FROM (SELECT rowid AS _gloss_r, snapshot_id AS _gloss_s, COLUMNS(* EXCLUDE (rowid, snapshot_id, change_type))::VARCHAR FROM c WHERE change_type = ''update_postimage'') UNPIVOT INCLUDE NULLS (v FOR col IN (COLUMNS(* EXCLUDE (_gloss_r, _gloss_s))))) '
       || 'SELECT CASE change_type WHEN ''insert'' THEN ''rows_came'' WHEN ''delete'' THEN ''rows_went'' ELSE ''rows_changed'' END AS measure, count(*) AS value, NULL AS note FROM c WHERE change_type <> ''update_preimage'' GROUP BY 1 '
       || 'UNION ALL SELECT ''column'', count(*), col FROM p JOIN q USING (_gloss_r, _gloss_s, col) WHERE p.v IS DISTINCT FROM q.v GROUP BY col '
       -- the lines the load's reader left out of the files of this table, stored by the build after this call began
       || coalesce((SELECT 'UNION ALL SELECT ''rows_rejected'', count(*), NULL FROM ' || gloss._lib.sql_name(t.schema_name, '_gloss', 'rejected')
                           || ' WHERE built_snapshot_id > ' || getvariable('since') || ' AND (part, object_name) = (' || gloss._lib.lit(v.part) || ', ' || gloss._lib.lit(v.object_name) || ') '
                    FROM _gloss_due v WHERE v.target = [t.schema_name, '', t.object_name] LIMIT 1), '')
       || 'UNION ALL SELECT ''read'', 0, ' || gloss._lib.lit('FROM gloss.load_change(' || gloss._lib.lit(gloss._lib.name(t.schema_name, t.object_name)) || ', ' || (getvariable('since') + 1) || ', ' || getvariable('base') || ')')
       || ') WHERE NOT EXISTS (FROM ' || gloss._lib.sql_name(v.schema_name, '_gloss', 'result') || ' WHERE kind = ''build'' AND error IS NOT NULL AND snapshot_id > ' || getvariable('since')
       || ' AND (part, object_name) = (' || gloss._lib.lit(v.part) || ', ' || gloss._lib.lit(v.object_name) || '))'
FROM gloss.objects t JOIN (SELECT target, any_value(schema_name) AS schema_name, any_value(part) AS part, any_value(object_name) AS object_name FROM _gloss_due GROUP BY 1) v
  ON v.target = [t.schema_name, t.part, t.object_name]
WHERE t.kind = 'table'
UNION ALL
-- a fact on something the call defined (a comment is a definition), or on a schema whose comment it wrote, whose property
-- or value the vocabulary does not know
SELECT 'facts_not_understood', o.schema_name,
       'SELECT concat_ws(''.'', schema_name, nullif(part, ''''), nullif(object_name, '''')) AS "on", concat_ws(''.'', nullif(column_name, ''''), property) || '': '' || problem AS measure, 1 AS value FROM _gloss_fact'
       || ' WHERE problem IS NOT NULL AND schema_name = ' || gloss._lib.lit(o.schema_name) || ' AND list_contains([' || string_agg(DISTINCT '[' || gloss._lib.lit(o.part) || ', ' || gloss._lib.lit(o.object_name) || ']', ', ') || '], [part, object_name]) ORDER BY 1, 2'
FROM (SELECT schema_name, part, object_name FROM o WHERE defined
      UNION ALL SELECT schema_name, '', '' FROM _gloss_touched WHERE (part, object_name) = ('_gloss', 'schema_comment') AND rows_changed) o
GROUP BY o.schema_name
UNION ALL
-- a view the call defined, or one above something it defined, that the engine no longer accepts: such a view has no
-- columns in the server's model. The engine's own words are asked for it; no row is read.
SELECT 'views_broken', concat_ws('.', v.schema_name, nullif(v.part, ''), v.object_name),
       'SELECT ''accepted'' AS measure, count(*) AS value FROM (DESCRIBE FROM ' || gloss._lib.sql_name(v.schema_name, v.part, v.object_name) || ')'
FROM _gloss_reached v WHERE v.kind = 'view' AND v.by_definition AND v.thing NOT IN (SELECT thing FROM gloss_model.column)
ORDER BY 1, 2;
