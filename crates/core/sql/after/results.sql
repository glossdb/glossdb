-- Generates what ends a run: the run itself, in each source and contract of this pass. No measurement is stored:
-- the state of a table, a view or a check is computed when it is read, now or AT (VERSION => n).
SELECT 'run' AS kind, schema_name, '' AS part, '' AS object_name,
       'INSERT INTO ' || gloss.sql_name(schema_name, '_gloss', 'run') || ' VALUES (getvariable(''base''))' AS run
FROM _gloss_unit ORDER BY schema_name;
