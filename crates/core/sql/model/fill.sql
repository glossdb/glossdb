-- What was read again goes into the model: `model_read`, with each thing by its place in `model_again`.
DELETE FROM gloss_model.column WHERE thing IN (SELECT unnest(getvariable('model_again')));
DELETE FROM gloss_model.column_edge WHERE thing IN (SELECT unnest(getvariable('model_again')));
DELETE FROM gloss_model.gone WHERE thing IN (SELECT unnest(getvariable('model_again')));
CREATE OR REPLACE TEMP TABLE _gloss_read AS
SELECT getvariable('model_again')[r.place] AS thing, r.* EXCLUDE (place)
FROM (SELECT unnest(from_json(getvariable('model_read'), '[{
  "place": "BIGINT", "columns": [["VARCHAR"]], "scans": [["VARCHAR"]], "issue": "VARCHAR",
  "lineage": {"columns": [[{"needs": ["VARCHAR"], "in_column": "VARCHAR"}]], "rows": [{"needs": ["VARCHAR"], "in_column": "VARCHAR"}]},
  "gone": [["VARCHAR"]]
}]')) AS r);
INSERT INTO gloss_model.column
SELECT thing, generate_subscripts(columns, 1), unnest(columns)[1], lower(unnest(columns)[2]) FROM _gloss_read;
-- What the plan scans and no path of texts reaches is a read of its own: a table looked up by a string. A view the
-- engine no longer accepts has no plan and keeps such a read, so that the view is read again when the table is back.
DELETE FROM gloss_model.reads WHERE evidence = 'plan' AND thing IN (
  SELECT thing FROM _gloss_read WHERE len(columns) > 0);
INSERT INTO gloss_model.reads
WITH RECURSIVE candidate AS MATERIALIZED (
  SELECT * FROM (SELECT thing, gloss._lib.scan(n) AS needs
                 FROM (SELECT thing, unnest(scans) AS n FROM _gloss_read))
  WHERE thing <> needs
  EXCEPT SELECT thing, needs FROM gloss_model.reads
),
-- a macro is expanded in the plan: the table it reads is reached through the macro and keeps that distance
covered(thing, needs) AS (
  SELECT e.thing, e.needs FROM gloss_model.reads e
  WHERE e.evidence = 'text' AND e.thing IN (SELECT thing FROM candidate)
  UNION
  SELECT c.thing, e.needs FROM covered c JOIN gloss_model.reads e ON c.needs = e.thing WHERE e.evidence = 'text'
)
SELECT thing, needs, 'plan' FROM candidate ANTI JOIN covered USING (thing, needs);
-- Each column with what its value is made from, and with no column name what decides the rows. A column made from
-- nothing of the lake (a constant, a file) ends at the view itself. A plan that was not followed gives no column:
-- one row says why (`basis` 'not read', the reason in `in_column`).
INSERT INTO gloss_model.column_edge
WITH inputs AS (
  SELECT r.thing, c.column_name, r.lineage.columns[c.column_order] AS sources
  FROM _gloss_read r JOIN gloss_model.column c USING (thing) WHERE r.issue IS NULL
  UNION ALL SELECT thing, '', lineage.rows FROM _gloss_read WHERE len(lineage.rows) > 0)
SELECT thing, column_name, IF(column_name = '', 'rows', 'value'),
       IF(src IS NULL, thing, gloss._lib.scan(src.needs)), src.in_column
FROM inputs LEFT JOIN unnest(sources) u(src) ON true
UNION ALL SELECT thing, '', 'not read', NULL, issue FROM _gloss_read WHERE issue IS NOT NULL;
INSERT INTO gloss_model.gone
SELECT r.thing, o.thing, r.g[2] FROM (SELECT thing, unnest(gone) AS g FROM _gloss_read) r
JOIN gloss._lib.here o ON o.kind = 'table' AND gloss._lib.sql_name(o.thing.schema_name, o.thing.part, o.thing.object_name) = r.g[1];
DELETE FROM gloss_model.at;
INSERT INTO gloss_model.at SELECT snapshot_id, schema_version FROM __ducklake_metadata_lake.ducklake_snapshot
WHERE snapshot_id = getvariable('model_to');
