-- Brings gloss_model.edge up to the lake: the rows of views that are gone or have a newer record go, the views
-- that came since `at` are read by the engine's parser. The columns of views that are gone go, and what was read of
-- their columns' sources. Then the model's mark is set to the snapshot `to`.
DELETE FROM gloss_model.edge WHERE view_id NOT IN (
  SELECT view_id FROM __ducklake_metadata_lake.ducklake_view WHERE end_snapshot IS NULL AND begin_snapshot <= getvariable('model_at'));
INSERT INTO gloss_model.edge
SELECT DISTINCT v.view_id, coalesce(t.value->>'catalog_name', ''), coalesce(t.value->>'schema_name', ''), t.value->>'table_name'
FROM __ducklake_metadata_lake.ducklake_view v, json_tree(json_serialize_sql(v.sql)::JSON) t
WHERE v.end_snapshot IS NULL AND v.begin_snapshot > getvariable('model_at') AND t.type = 'OBJECT' AND t.value->>'type' = 'BASE_TABLE';
DELETE FROM gloss_model.column WHERE view_id NOT IN (SELECT view_id FROM __ducklake_metadata_lake.ducklake_view WHERE end_snapshot IS NULL);
DELETE FROM gloss_model.column_edge WHERE view_id NOT IN (SELECT view_id FROM __ducklake_metadata_lake.ducklake_view WHERE end_snapshot IS NULL);
DELETE FROM gloss_model.at;
INSERT INTO gloss_model.at SELECT snapshot_id, schema_version FROM __ducklake_metadata_lake.ducklake_snapshot
WHERE snapshot_id = getvariable('model_to');
