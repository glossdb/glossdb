-- Generates the row for a step that could not run: stored as its result, with the engine's error. Red, not a stop.
SELECT 'INSERT INTO ' || gloss._lib.sql_name(getvariable('schema_name'), '_gloss', 'result')
       || ' VALUES (getvariable(''kind''), getvariable(''part''), getvariable(''object_name''), '''', '
       || 'CASE getvariable(''kind'') WHEN ''measure'' THEN ''row_count'' ELSE ''rows'' END, NULL, getvariable(''error''), getvariable(''base''))' AS run;
