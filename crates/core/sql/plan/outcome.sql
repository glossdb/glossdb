-- Generates the row for a step's outcome: the engine's error where it could not run (red, not a stop), none where a
-- refusal is over.
SELECT 'INSERT INTO ' || gloss._lib.sql_name(getvariable('schema_name'), '_gloss', 'result')
       || ' VALUES (getvariable(''kind''), getvariable(''part''), getvariable(''object_name''), '''', '
       || 'CASE getvariable(''kind'') WHEN ''measure'' THEN ''row_count'' ELSE ''rows'' END, NULL, getvariable(''error''), getvariable(''base''))' AS run;
