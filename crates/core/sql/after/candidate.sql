-- The sources and contracts this pass looks at: those something happened in since the last finished pass
-- (`mark`), by DuckLake's record of the snapshots since, and those whose views read one of them. A process that
-- has finished no pass yet looks at every one once.
CREATE OR REPLACE TEMP TABLE _gloss_candidate AS
WITH live AS (SELECT schema_name FROM gloss.schema_path WHERE live AND part = '' AND schema_name NOT IN ('gloss', 'main')),
ids AS (
  SELECT DISTINCT unnest(e.value)::BIGINT AS id
  FROM (SELECT unnest(map_entries(changes)) AS e FROM lake.snapshots() WHERE snapshot_id > getvariable('mark'))
  WHERE e.key IN ('tables_inserted_into', 'tables_deleted_from', 'tables_altered', 'inlined_insert', 'inlined_delete', 'views_altered')),
touched AS (
  -- a table or view whose rows, shape or comment changed, or that came or went; a part of the metadata among them
  SELECT DISTINCT o.schema_name FROM gloss.object o
  WHERE o.object_id IN (FROM ids) OR o.snapshot_id > getvariable('mark')
  UNION
  SELECT p.schema_name FROM gloss.schema_path p JOIN __ducklake_metadata_lake.ducklake_schema s USING (schema_id)
  WHERE s.begin_snapshot > getvariable('mark') OR s.end_snapshot > getvariable('mark'))
SELECT schema_name FROM live WHERE getvariable('mark') < 0
UNION
SELECT schema_name FROM live SEMI JOIN touched USING (schema_name)
UNION
SELECT r.schema_name FROM _gloss_reads r JOIN touched t ON t.schema_name = r.in_schema WHERE r.schema_name IN (FROM live);
