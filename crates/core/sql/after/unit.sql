-- The sources and contracts this pass works on: of those it looks at, the ones not up to date that read nothing
-- which is itself not up to date. Up to date: the last run read a snapshot not older than the last change in the
-- schema (a table, a view, a comment, a load asked for, what is stated on the schema) and in what its views read
-- elsewhere; gloss.build_state('<schema>') answers the same for one. What the pass does not look at was up to
-- date at the last finished pass and nothing happened in it since.
-- Two that read each other do not wait for each other: they are brought up to date in the same pass.
CREATE OR REPLACE TEMP TABLE _gloss_unit AS
WITH c AS MATERIALIZED (FROM gloss.last_change(since := getvariable('mark'))),
rd AS MATERIALIZED (SELECT DISTINCT schema_name, in_schema, in_part, in_object FROM gloss.reads
                    WHERE in_schema <> schema_name AND schema_name IN (FROM _gloss_candidate)),
x AS (
  SELECT k.schema_name,
         (SELECT max(built_snapshot_id) FROM _gloss_rows_run r WHERE r.schema_name = k.schema_name) AS built_snapshot_id,
         greatest(coalesce((SELECT max(caller_snapshot_id) FROM c WHERE c.schema_name = k.schema_name), 0),
                  coalesce((SELECT max(snapshot_id) FROM _gloss_rows_schema_comment s WHERE s.schema_name = k.schema_name), 0),
                  coalesce((SELECT max(snapshot_id) FROM _gloss_rows_load l WHERE l.schema_name = k.schema_name), 0),
                  coalesce((SELECT max(c.snapshot_id) FROM rd JOIN c ON (c.schema_name, c.part, c.object_name) = (rd.in_schema, rd.in_part, rd.in_object)
                            WHERE rd.schema_name = k.schema_name), 0)) AS changed_snapshot_id
  FROM _gloss_candidate k),
y AS MATERIALIZED (SELECT *, coalesce(built_snapshot_id >= changed_snapshot_id, false) AS up_to_date FROM x)
SELECT x.schema_name, x.built_snapshot_id, x.changed_snapshot_id FROM y x
WHERE NOT x.up_to_date AND NOT EXISTS (
  FROM rd JOIN y ON y.schema_name = rd.in_schema WHERE rd.schema_name = x.schema_name AND NOT y.up_to_date
  AND NOT EXISTS (FROM rd back WHERE back.schema_name = y.schema_name AND back.in_schema = x.schema_name));
