-- What was read again goes into the model: `model_read`, with each thing by its place in `model_again`.
DELETE FROM gloss_model.column WHERE thing IN (SELECT unnest(getvariable('model_again')));
DELETE FROM gloss_model.column_edge WHERE thing IN (SELECT unnest(getvariable('model_again')));
DELETE FROM gloss_model.gone WHERE thing IN (SELECT unnest(getvariable('model_again')));
CREATE OR REPLACE TEMP TABLE _gloss_read AS
SELECT getvariable('model_again')[r.place] AS thing, r.* EXCLUDE (place)
FROM (SELECT unnest(from_json(getvariable('model_read'), '[{"place": "BIGINT", "columns": [["VARCHAR"]], "edges": [{"position": "BIGINT", "basis": "VARCHAR", "needs": ["VARCHAR"], "in_column": "VARCHAR"}], "gone": [["VARCHAR"]]}]')) AS r);
INSERT INTO gloss_model.column
SELECT thing, generate_subscripts(columns, 1), unnest(columns)[1], lower(unnest(columns)[2]) FROM _gloss_read;
CREATE OR REPLACE TEMP TABLE _gloss_edge AS
SELECT thing, e.position, e.basis, e.in_column,
       CASE WHEN len(e.needs) > 0 THEN gloss._lib.thing(e.needs[1], CASE len(e.needs) WHEN 3 THEN e.needs[2] ELSE '' END, e.needs[-1], 'table') END AS needs
FROM (SELECT thing, unnest(edges) AS e FROM _gloss_read);
INSERT INTO gloss_model.column_edge
SELECT e.thing, coalesce(c.column_name, ''), CASE e.basis WHEN 'no plan' THEN 'not read' ELSE e.basis END, CASE e.basis WHEN 'value' THEN coalesce(e.needs, e.thing) ELSE e.needs END, e.in_column
FROM _gloss_edge e LEFT JOIN gloss_model.column c ON c.thing = e.thing AND c.column_order = e.position
-- the engine writes no plan of a query over a file: where the view names nothing of the lake, its columns end there
WHERE e.basis <> 'no plan' OR e.thing IN (SELECT thing FROM gloss_model.edge WHERE relationship = 'reads')
UNION ALL
SELECT c.thing, c.column_name, 'value', c.thing, NULL FROM gloss_model.column c
WHERE c.thing IN (SELECT thing FROM _gloss_edge WHERE basis = 'no plan') AND c.thing NOT IN (SELECT thing FROM gloss_model.edge WHERE relationship = 'reads');
INSERT INTO gloss_model.gone
SELECT r.thing, o.thing, r.g[2] FROM (SELECT thing, unnest(gone) AS g FROM _gloss_read) r
JOIN gloss._lib.here o ON o.kind = 'table' AND gloss._lib.sql_name(o.thing.schema_name, o.thing.part, o.thing.object_name) = r.g[1];
DELETE FROM gloss_model.at;
INSERT INTO gloss_model.at SELECT snapshot_id, schema_version FROM __ducklake_metadata_lake.ducklake_snapshot
WHERE snapshot_id = getvariable('model_to');
