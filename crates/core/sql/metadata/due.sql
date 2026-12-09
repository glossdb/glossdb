-- The sources and contracts whose metadata part is not whole, from DuckLake's record: a schema made in a way the
-- server did not see at the door.
CREATE OR REPLACE TEMP TABLE _gloss_part AS
SELECT p.schema_name FROM gloss.schema_path p
WHERE p.live AND p.part = '' AND p.schema_name NOT IN ('gloss', 'main')
  AND (SELECT count(*) FROM gloss.object o JOIN gloss.metadata() m ON m.table_name = o.object_name
       WHERE o.live AND o.kind = 'table' AND (o.schema_name, o.part) = (p.schema_name, '_gloss')) < (SELECT count(*) FROM gloss.metadata());
