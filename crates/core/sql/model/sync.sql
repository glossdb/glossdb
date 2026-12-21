-- Brings the model up to the lake, from the snapshot `model_at` it stands at to `model_to`.
-- What was defined since: what came or went, and the tables whose columns did.
SET VARIABLE model_defined = (SELECT coalesce(list(DISTINCT thing), []) FROM (
  SELECT thing FROM gloss._lib.named WHERE begin_snapshot > getvariable('model_at') OR end_snapshot > getvariable('model_at')
  UNION ALL
  SELECT o.thing FROM __ducklake_metadata_lake.ducklake_column c JOIN gloss._lib.here o ON o.object_id = c.table_id
  WHERE c.begin_snapshot > getvariable('model_at') OR c.end_snapshot > getvariable('model_at')));
-- Follow the old reads before removing them. Every new read is owned by a changed or rebound
-- definition, already in this set. A new outgoing edge cannot add a consumer of its owner.
-- Retry unavailable bindings on DDL, including a missing string input after a cold start.
SET VARIABLE model_again = (
  WITH seeds AS (SELECT unnest(getvariable('model_defined')) AS thing
                  UNION SELECT thing FROM gloss_model.issue
                        WHERE state IN ('broken', 'unknown') AND len(getvariable('model_defined')) > 0)
  SELECT coalesce(list(thing), []) FROM gloss._lib.reached(
    (SELECT list({'thing': thing, 'by_rows': false, 'by_definition': true}) FROM seeds), false));
-- Who reads whom: the texts of the views and macros among it, a macro's in each of its forms. The server's own are not
-- read, and its macros are no part of the graph, like the engine's functions.
DELETE FROM gloss_model.reads WHERE thing IN (SELECT unnest(getvariable('model_defined')));
INSERT INTO gloss_model.reads
WITH t AS MATERIALIZED (
  SELECT * FROM (SELECT o.thing, v.sql FROM gloss._lib.here o JOIN __ducklake_metadata_lake.ducklake_view v ON v.view_id = o.object_id AND v.end_snapshot IS NULL
                 UNION ALL
                 SELECT o.thing, CASE i.type WHEN 'scalar' THEN 'SELECT ' ELSE '' END || i.sql
                 FROM gloss._lib.here o JOIN __ducklake_metadata_lake.ducklake_macro_impl i ON i.macro_id = o.object_id)
  WHERE thing.schema_name <> 'gloss' AND thing IN (SELECT unnest(getvariable('model_defined'))))
SELECT DISTINCT t.thing, n.thing, 'text' FROM t, gloss._lib.names(t.sql) n
-- a call is of a macro where the lake has or had one there: `k.upper()` is the engine's function on a column
WHERE n.thing.kind = 'table or view' OR (n.thing.schema_name <> 'gloss' AND n.thing IN (SELECT thing FROM gloss._lib.named));
-- Who is filled by whom: the newest comment on each view, also where it was stated on the view that had the name before.
DELETE FROM gloss_model.target;
INSERT INTO gloss_model.target
WITH requested AS (
  SELECT thing AS producer, snapshot_id, gloss._lib.asked(CASE WHEN json_valid(comment) THEN comment::JSON->'table' END) AS t
  FROM gloss._lib.object_comments WHERE thing IN (SELECT thing FROM gloss._lib.here WHERE kind = 'view')),
history AS (
  SELECT *, CASE WHEN t IS NOT NULL THEN gloss._lib.thing(t.schema_name, t.part, t.object_name, 'table') END AS destination
  FROM requested),
-- A metadata edit that keeps the same target must neither reload it nor hide its last outcome.
changes AS (
  SELECT *, destination IS DISTINCT FROM lag(destination) OVER (PARTITION BY producer ORDER BY snapshot_id) AS changed
  FROM history),
latest AS (
  SELECT *, max(snapshot_id) FILTER (changed) OVER (PARTITION BY producer) AS target_since FROM changes
  QUALIFY row_number() OVER (PARTITION BY producer ORDER BY snapshot_id DESC) = 1)
SELECT v.schema_name, v.part, v.object_name, producer, destination,
       [coalesce(s.schema_name, t.schema_name), coalesce(s.part, t.part), coalesce(o.object_name, t.object_name)],
       count(*) OVER (PARTITION BY destination), target_since
FROM latest JOIN gloss._lib.here v ON v.thing = producer AND v.kind = 'view'
LEFT JOIN gloss._lib.here o ON o.thing = destination
LEFT JOIN gloss.schemas s ON lower(s.schema_name) = destination.schema_name AND lower(s.part) = destination.part
WHERE destination IS NOT NULL;
