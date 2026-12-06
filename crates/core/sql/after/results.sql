-- Generates what ends a run: the run itself. No measurement is stored: the state of a table, a view or a check
-- is computed when it is read, now or AT (VERSION => n).
SELECT 'run' AS kind, '' AS schema_name, '' AS part, '' AS object_name, 'INSERT INTO gloss.run SELECT schema_name, getvariable(''base'') FROM _gloss_unit' AS run;
