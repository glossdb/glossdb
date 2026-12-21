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
-- Read both value and row sources before column-less constants are encoded as self references.
-- Retire old inferred reads only after sync.sql used the previous graph to find affected dependents.
DELETE FROM gloss_model.edge WHERE evidence = 'plan' AND thing IN (SELECT unnest(getvariable('model_again')));
INSERT INTO gloss_model.edge
WITH RECURSIVE candidate AS MATERIALIZED (
  SELECT DISTINCT thing, needs FROM _gloss_edge
  WHERE needs IS NOT NULL AND thing <> needs AND basis IN ('rows','value')
  EXCEPT SELECT thing, needs FROM gloss_model.edge WHERE evidence = 'text'
),
-- Macros expand in the plan. A scan reachable via explicit reads already has a path and keeps that distance.
covered(thing, needs) AS (
  SELECT e.thing, e.needs FROM gloss_model.edge e
  WHERE e.evidence = 'text' AND e.thing IN (SELECT thing FROM candidate)
  UNION
  SELECT c.thing, e.needs FROM covered c JOIN gloss_model.edge e ON c.needs = e.thing WHERE e.evidence = 'text'
)
SELECT thing, 'reads', 'plan', needs FROM candidate ANTI JOIN covered USING (thing, needs);
INSERT INTO gloss_model.column_edge
SELECT e.thing, coalesce(c.column_name, ''), CASE e.basis WHEN 'no plan' THEN 'not read' ELSE e.basis END, CASE e.basis WHEN 'value' THEN coalesce(e.needs, e.thing) ELSE e.needs END, e.in_column
FROM _gloss_edge e LEFT JOIN gloss_model.column c ON c.thing = e.thing AND c.column_order = e.position
-- the engine writes no plan of a query over a file
WHERE e.basis <> 'no plan' OR e.thing IN (SELECT thing FROM gloss_model.edge WHERE relationship = 'reads');
-- the columns of a view that names nothing of the lake end there
INSERT INTO gloss_model.column_edge
SELECT c.thing, c.column_name, 'value', c.thing, NULL FROM gloss_model.column c
WHERE c.thing IN (SELECT unnest(getvariable('model_again'))) AND c.thing NOT IN (SELECT thing FROM gloss_model.column_edge);
INSERT INTO gloss_model.gone
SELECT r.thing, o.thing, r.g[2] FROM (SELECT thing, unnest(gone) AS g FROM _gloss_read) r
JOIN gloss._lib.here o ON o.kind = 'table' AND gloss._lib.sql_name(o.thing.schema_name, o.thing.part, o.thing.object_name) = r.g[1];
DELETE FROM gloss_model.at;
INSERT INTO gloss_model.at SELECT snapshot_id, schema_version FROM __ducklake_metadata_lake.ducklake_snapshot
WHERE snapshot_id = getvariable('model_to');
