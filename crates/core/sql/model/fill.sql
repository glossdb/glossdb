-- What was read again goes into the model: `model_read`, with each thing by its place in `model_again`.
DELETE FROM gloss_model.column WHERE thing IN (SELECT unnest(getvariable('model_again')));
DELETE FROM gloss_model.column_edge WHERE thing IN (SELECT unnest(getvariable('model_again')));
DELETE FROM gloss_model.issue WHERE thing IN (SELECT unnest(getvariable('model_again')));
DELETE FROM gloss_model.gone WHERE thing IN (SELECT unnest(getvariable('model_again')));
CREATE OR REPLACE TEMP TABLE _gloss_read AS
SELECT getvariable('model_again')[r.place] AS thing, r.* EXCLUDE (place)
FROM (SELECT unnest(from_json(getvariable('model_read'), '[{"place": "BIGINT", "columns": [["VARCHAR"]], "scans": [["VARCHAR"]], "issue": {"state": "VARCHAR", "reason": "VARCHAR"}, "edges": [{"position": "BIGINT", "needs": ["VARCHAR"], "in_column": "VARCHAR"}], "gone": [["VARCHAR"]]}]')) AS r);
INSERT INTO gloss_model.column
SELECT thing, generate_subscripts(columns, 1), unnest(columns)[1], lower(unnest(columns)[2]) FROM _gloss_read;
CREATE OR REPLACE TEMP TABLE _gloss_edge AS
SELECT thing, e.position, e.in_column,
       CASE WHEN len(e.needs) > 0 THEN gloss._lib.thing(e.needs[1], CASE len(e.needs) WHEN 3 THEN e.needs[2] ELSE '' END, e.needs[-1], 'table') END AS needs
FROM (SELECT thing, unnest(edges) AS e FROM _gloss_read);
INSERT INTO gloss_model.issue
SELECT thing, issue.state, issue.reason FROM _gloss_read WHERE issue IS NOT NULL;
-- Keep a missing input as a repair hint only while the same view is broken. sync.sql already
-- removed edges owned by definitions that were replaced or dropped.
DELETE FROM gloss_model.edge WHERE evidence = 'plan' AND thing IN (
  SELECT thing FROM _gloss_read WHERE issue.state IS DISTINCT FROM 'broken');
INSERT INTO gloss_model.edge
WITH RECURSIVE candidate AS MATERIALIZED (
  SELECT * FROM (SELECT thing, gloss._lib.thing(n[1], IF(len(n) = 3, n[2], ''), n[-1], 'table') AS needs
                 FROM (SELECT thing, unnest(scans) AS n FROM _gloss_read))
  WHERE thing <> needs
  EXCEPT SELECT thing, needs FROM gloss_model.edge WHERE relationship = 'reads'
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
SELECT e.thing, coalesce(c.column_name, ''), IF(e.position IS NULL, 'rows', 'value'),
       coalesce(e.needs, e.thing), e.in_column
FROM _gloss_edge e LEFT JOIN gloss_model.column c ON c.thing = e.thing AND c.column_order = e.position;
-- the columns of a view that names nothing of the lake end there
INSERT INTO gloss_model.column_edge
SELECT c.thing, c.column_name, 'value', c.thing, NULL FROM gloss_model.column c
WHERE c.thing IN (SELECT thing FROM _gloss_read WHERE issue IS NULL AND len(edges) = 0);
INSERT INTO gloss_model.gone
SELECT r.thing, o.thing, r.g[2] FROM (SELECT thing, unnest(gone) AS g FROM _gloss_read) r
JOIN gloss._lib.here o ON o.kind = 'table' AND gloss._lib.sql_name(o.thing.schema_name, o.thing.part, o.thing.object_name) = r.g[1];
DELETE FROM gloss_model.at;
INSERT INTO gloss_model.at SELECT snapshot_id, schema_version FROM __ducklake_metadata_lake.ducklake_snapshot
WHERE snapshot_id = getvariable('model_to');
