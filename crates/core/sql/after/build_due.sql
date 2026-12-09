-- The kept tables this run builds. A source's table is read from its files when a load was asked for after its
-- last build, or when its build view was changed after it: a comment, a filter or a check reads no file. A contract's table is built
-- once per run (built or refused: a result at or after the change that made the run due). Left for the next
-- pass: a view that reads a table another one of them is about to fill.
CREATE OR REPLACE TEMP TABLE _gloss_build AS
WITH built AS (SELECT schema_name, part, object_name, max(built_snapshot_id) AS built_snapshot_id FROM _gloss_result WHERE kind = 'build' GROUP BY ALL),
due AS (
  SELECT k.* FROM _gloss_kept k JOIN _gloss_unit u USING (schema_name) LEFT JOIN built b USING (schema_name, part, object_name)
  WHERE CASE WHEN k.source THEN EXISTS (FROM _gloss_load l WHERE l.schema_name = k.schema_name AND l.snapshot_id > coalesce(b.built_snapshot_id, -1))
             -- what was appended stays: a changed build view appends nothing again, the next load reads through it
             OR k.delivery <> 'append' AND EXISTS (FROM gloss.last_change(since := getvariable('mark')) c WHERE (c.schema_name, c.part, c.object_name) = (k.schema_name, k.part, k.object_name) AND c.caller_snapshot_id > coalesce(b.built_snapshot_id, -1))
        ELSE coalesce(b.built_snapshot_id < u.changed_snapshot_id, true) END)
SELECT d.*, '_gloss_in_' || row_number() OVER (ORDER BY schema_name, part, object_name) AS delivered FROM due d WHERE NOT EXISTS (
  FROM _gloss_reads r JOIN due o ON o.target = [r.in_schema, r.in_part, r.in_object]
  WHERE (r.schema_name, r.part, r.object_name) = (d.schema_name, d.part, d.object_name));
