-- What the snapshots after `since` touched, by DuckLake's record of them: each table and view that came, whose
-- definition changed (`defined`: its text, its columns or a comment on it; `came`: it is new or has a new text) or
-- whose rows changed (`rows_changed`).
-- A view that came gives other rows than whatever had its name before: a replaced output counts as rows changed.
-- Read once after the caller's commit, for the plan, and once after the server's work, for the answer.
SET VARIABLE base = (SELECT id FROM lake.current_snapshot());
CREATE OR REPLACE TEMP TABLE _gloss_touched AS
WITH ids AS (
  SELECT unnest(e.value)::BIGINT AS object_id, bool_or(e.key IN ('tables_altered', 'views_altered')) AS altered,
         bool_or(e.key NOT IN ('tables_altered', 'views_altered')) AS rows_changed
  FROM (SELECT unnest(map_entries(changes)) AS e FROM lake.snapshots() WHERE snapshot_id > getvariable('since'))
  WHERE e.key IN ('tables_inserted_into', 'tables_deleted_from', 'tables_altered', 'inlined_insert', 'inlined_delete', 'views_altered') GROUP BY 1)
SELECT o.object_id, o.kind, o.schema_name, o.part, o.object_name,
       o.snapshot_id > getvariable('since') AS came, o.snapshot_id > getvariable('since') OR coalesce(i.altered, false) AS defined, coalesce(i.rows_changed, false) OR (o.kind = 'view' AND o.snapshot_id > getvariable('since')) AS rows_changed
FROM gloss.objects o LEFT JOIN ids i USING (object_id)
WHERE o.schema_name <> 'gloss' AND (o.snapshot_id > getvariable('since') OR i.object_id IS NOT NULL);
-- The sources a load was asked for: an insert into `<source>._gloss.load` is in a snapshot's record like any other.
CREATE OR REPLACE TEMP TABLE _gloss_loaded AS
SELECT schema_name FROM _gloss_touched WHERE (part, object_name) = ('_gloss', 'load') AND rows_changed;
-- Every view that reads something of it, something that went, or a table of a source a load was asked for, through
-- every view between:
-- `by_rows` above something whose rows changed, `by_definition` above something that was defined. A load's tables
-- are among the starting points before they are filled, so that what is stated above them is read with the rest.
CREATE OR REPLACE TEMP TABLE _gloss_down AS
WITH RECURSIVE d(object_id, by_rows, by_definition) AS (
  SELECT e.view_id, t.rows_changed, t.defined
  FROM (SELECT schema_name, part, object_name, rows_changed, defined FROM _gloss_touched WHERE part <> '_gloss'
        UNION ALL SELECT schema_name, part, object_name, false, false FROM gloss.objects
                  WHERE kind = 'table' AND part = '' AND schema_name IN (FROM _gloss_loaded)
        -- what went is no object any more: the views above its name are above a changed definition
        UNION ALL SELECT schema_name, part, object_name, false, true FROM gloss._lib.named
                  WHERE end_snapshot > getvariable('since') AND schema_name <> 'gloss' AND part <> '_gloss') t
  JOIN gloss._lib.edge e ON (e.in_schema, e.in_part, e.in_object) = (t.schema_name, t.part, t.object_name)
  UNION
  SELECT e.view_id, d.by_rows, d.by_definition FROM d JOIN gloss.objects o USING (object_id)
  JOIN gloss._lib.edge e ON (e.in_schema, e.in_part, e.in_object) = (o.schema_name, o.part, o.object_name))
SELECT o.*, bool_or(d.by_rows) AS by_rows, bool_or(d.by_definition) AS by_definition FROM d JOIN gloss.objects o USING (object_id) GROUP BY ALL;
-- The sources and contracts the call concerns: those something of it was touched or dropped in, and those of the
-- views above. Their facts are read once (plan/facts.sql); nothing is read of any other. A source or a contract is
-- a schema with its `_gloss`: a table in `main` is touched like any other and has no facts.
CREATE OR REPLACE TEMP TABLE _gloss_schema AS
SELECT schema_name FROM (
  SELECT schema_name FROM _gloss_touched WHERE part <> '_gloss' UNION SELECT schema_name FROM _gloss_loaded
  UNION SELECT schema_name FROM _gloss_down
  UNION SELECT schema_name FROM gloss._lib.named WHERE end_snapshot > getvariable('since') AND schema_name <> 'gloss' AND part <> '_gloss')
WHERE schema_name IN (SELECT schema_name FROM gloss.schemas WHERE part = '_gloss');
