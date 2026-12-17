-- The columns tables had and no longer have, for the tables that a view the engine does not accept may name: each with
-- the snapshot before it went and the table's name then, where its type is read.
SELECT gloss._lib.sql_name(o.thing.schema_name, o.thing.part, o.thing.object_name) AS name, c.column_name,
       'SELECT ' || gloss._lib.ident(c.column_name) || ' FROM lake.' || gloss._lib.sql_name(n.schema_name, n.part, n.object_name) || ' AT (VERSION => ' || (c.end_snapshot - 1) || ')' AS had
FROM (SELECT table_id, arg_max(column_name, end_snapshot) AS column_name, max(end_snapshot) AS end_snapshot
      FROM __ducklake_metadata_lake.ducklake_column c WHERE end_snapshot IS NOT NULL AND parent_column IS NULL
      AND NOT EXISTS (FROM __ducklake_metadata_lake.ducklake_column l WHERE l.table_id = c.table_id AND l.parent_column IS NULL AND l.end_snapshot IS NULL AND lower(l.column_name) = lower(c.column_name))
      GROUP BY table_id, lower(column_name)) c
JOIN gloss._lib.here o ON o.object_id = c.table_id
JOIN gloss._lib.named n ON n.object_id = c.table_id AND n.begin_snapshot < c.end_snapshot AND (n.end_snapshot IS NULL OR n.end_snapshot >= c.end_snapshot)
WHERE o.kind = 'table' AND o.thing IN (SELECT needs FROM gloss_model.edge)
ORDER BY 1, 2;
