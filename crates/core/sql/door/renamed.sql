-- Generates the row that carries a view's reading to its new name: the newest one under the old name, again.
SELECT 'INSERT INTO ' || t || ' SELECT part, getvariable(''object_name''), statement, columns, reads, reading FROM ' || t
       || ' WHERE (part, object_name) = (getvariable(''part''), getvariable(''from_name'')) ORDER BY rowid DESC LIMIT 1' AS run
FROM (SELECT gloss.sql_name(getvariable('schema_name'), '_gloss', 'reading') AS t);
