-- Have the lake's definitions moved since the model was brought up to date? One row if so: the lake's newest
-- snapshot, and the snapshot the model stands at (-1: never filled). DuckLake's version of the definitions moves
-- with every table, view, schema or comment that comes, changes or goes, and with no row.
SELECT s.snapshot_id, coalesce((SELECT max(snapshot_id) FROM gloss_model.at), -1) AS at
FROM __ducklake_metadata_lake.ducklake_snapshot s
WHERE s.snapshot_id = (SELECT max(snapshot_id) FROM __ducklake_metadata_lake.ducklake_snapshot)
  AND s.schema_version IS DISTINCT FROM (SELECT max(schema_version) FROM gloss_model.at);
