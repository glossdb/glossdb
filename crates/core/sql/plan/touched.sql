-- What the snapshots after `since` touched, by DuckLake's record of them: each table and view that came, whose
-- definition changed (`defined`: its text, its columns or a comment on it) or
-- whose rows changed (`rows_changed`).
-- A view or macro that came gives other rows than whatever had its name before, and so does a table that replaced
-- another one, even across a drop and later repair. A recreated metadata table is not a load request.
-- Read once after the caller's commit, for the plan, and once after the server's work, for the answer.
SET VARIABLE base = (SELECT id FROM lake.current_snapshot());
CREATE OR REPLACE TEMP TABLE _gloss_touched AS
WITH ids AS (
  SELECT unnest(e.value)::BIGINT AS object_id, bool_or(e.key IN ('tables_altered', 'views_altered')) AS altered,
         bool_or(e.key NOT IN ('tables_altered', 'views_altered')) AS rows_changed
  FROM (SELECT unnest(map_entries(changes)) AS e FROM lake.snapshots() WHERE snapshot_id > getvariable('since'))
  WHERE e.key IN ('tables_inserted_into', 'tables_deleted_from', 'tables_altered', 'inlined_insert', 'inlined_delete', 'views_altered') GROUP BY 1)
SELECT o.thing, o.object_id, o.kind, o.schema_name, o.part, o.object_name,
       o.snapshot_id > getvariable('since') OR coalesce(i.altered, false) AS defined,
       coalesce(i.rows_changed, false)
       -- Adding a column can repair a binding or change values via a default, with no insert.
       OR (coalesce(i.altered, false) AND o.kind = 'table' AND EXISTS (
         FROM __ducklake_metadata_lake.ducklake_column c
         WHERE c.table_id = o.object_id AND c.begin_snapshot > getvariable('since')))
       OR (o.snapshot_id > getvariable('since') AND
         (o.kind <> 'table' OR EXISTS (FROM gloss._lib.named old WHERE old.thing = o.thing
              AND old.end_snapshot IS NOT NULL AND o.part <> '_gloss'
              AND (old.object_id <> o.object_id OR old.end_snapshot < o.snapshot_id)))) AS rows_changed
FROM gloss._lib.here o LEFT JOIN ids i USING (object_id)
WHERE o.schema_name <> 'gloss' AND (o.snapshot_id > getvariable('since') OR i.object_id IS NOT NULL);
-- The sources a load was asked for: an insert into `<source>._gloss.load` is in a snapshot's record like any other.
CREATE OR REPLACE TEMP TABLE _gloss_loaded AS
SELECT schema_name FROM _gloss_touched WHERE (part, object_name) = ('_gloss', 'load') AND rows_changed;
-- What the call reaches, itself included: `by_rows` from something whose rows changed, `by_definition` from something
-- that was defined or went. Before the server's work (`planned`) that goes on through the tables it is about to fill. They
-- start at their views: where a load was asked for, and where a target changed or its table is missing.
SET VARIABLE changed = (SELECT coalesce(list({'thing': thing, 'by_rows': by_rows, 'by_definition': by_definition}), []) FROM (
  SELECT thing, rows_changed AS by_rows, defined AS by_definition FROM _gloss_touched WHERE part <> '_gloss'
  UNION ALL
  -- Only explicit readers depend on authored metadata. Server outcomes never feed work back.
  SELECT e.thing, t.rows_changed, t.defined FROM _gloss_touched t JOIN gloss_model.reads e ON e.needs = t.thing
  WHERE t.part = '_gloss' AND t.object_name IN ('question', 'decision', 'remark', 'schema_comment')
  UNION ALL
  -- A missing plan can hide a dependency. Reconsider that view on data changes without inventing
  -- an edge to every table. Source loads still require the normal delivery event.
  SELECT thing, true, false FROM gloss_model.issue WHERE state = 'unknown'
    AND (EXISTS (FROM _gloss_touched WHERE rows_changed AND part <> '_gloss') OR EXISTS (FROM _gloss_loaded))
  UNION ALL
  SELECT thing, false, true FROM gloss._lib.named WHERE end_snapshot > getvariable('since') AND schema_name <> 'gloss' AND part <> '_gloss'
  UNION ALL
  SELECT producer, true, false FROM gloss_model.target b LEFT JOIN _gloss_touched t ON t.thing = b.producer
  WHERE getvariable('planned') AND (b.schema_name IN (FROM _gloss_loaded)
    OR b.target_since > getvariable('since') OR (t.defined AND b.destination NOT IN (SELECT thing FROM gloss._lib.here)))));
CREATE OR REPLACE TEMP TABLE _gloss_reached AS
SELECT o.*, r.by_rows, r.by_definition FROM gloss._lib.reached(getvariable('changed'), getvariable('planned')) r JOIN gloss._lib.here o USING (thing);
