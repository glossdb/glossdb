-- The tables this call makes the server fill, in the order to fill them: four steps.
-- 1. The views that ask for a table. A view's comment asks for it (`table`), by what its source says a delivery is:
-- `full` (the whole table), `patch` (new and changed rows) or `append` (new rows).
CREATE OR REPLACE TEMP TABLE _gloss_target AS
WITH f AS (SELECT schema_name, part, object_name, max(value) FILTER (property = 'table') AS t, max(value) FILTER (property = 'key') AS k
           FROM _gloss_fact WHERE column_name = '' AND object_name <> '' GROUP BY ALL),
v AS (SELECT f.schema_name, f.part, f.object_name,
             CASE WHEN json_array_length(f.t) = 2 THEN [f.t->>0, '', f.t->>1] ELSE TRY_CAST(f.t AS VARCHAR[]) END AS target,
             CASE WHEN json_type(f.k) = 'ARRAY' AND json_array_length(f.k) > 0 THEN TRY_CAST(f.k AS VARCHAR[]) END AS key,
             coalesce(s.value->>'delivery', 'full') AS delivery, s.value IS NOT NULL AS source
      FROM f LEFT JOIN _gloss_fact s ON s.property = 'source' AND s.object_name = '' AND s.schema_name = f.schema_name
      WHERE json_type(f.t) = 'ARRAY' AND json_array_length(f.t) IN (2, 3))
-- `asked`: the call asks for the table anew. Its view came (it is new or has a new text), or something was stated
-- on the view and the table is not there yet. What is stated on a view whose table stands asks for nothing.
SELECT v.*, coalesce(t.came OR (t.defined AND x.object_id IS NULL), false) AS asked
FROM v LEFT JOIN _gloss_touched t USING (schema_name, part, object_name)
       LEFT JOIN gloss.objects x ON [x.schema_name, x.part, x.object_name] = v.target;
-- 2. What the call reaches: what it touched, the tables a load fills, the views that read either, the tables those fill.
-- A view on which something was stated gives the rows it gave before: it reaches nothing.
CREATE OR REPLACE TEMP TABLE _gloss_reach AS
WITH RECURSIVE reach(schema_name, part, object_name) AS (
  SELECT schema_name, part, object_name FROM _gloss_touched WHERE part <> '_gloss' AND (kind <> 'view' OR came)
  UNION SELECT target[1], target[2], target[3] FROM _gloss_target WHERE source AND schema_name IN (FROM _gloss_loaded)
  UNION
  SELECT x.schema_name, x.part, x.object_name FROM reach r, LATERAL (
    SELECT o.schema_name, o.part, o.object_name FROM gloss._lib.edge e JOIN gloss.objects o ON o.object_id = e.view_id
    WHERE (e.in_schema, e.in_part, e.in_object) = (r.schema_name, r.part, r.object_name)
    UNION ALL SELECT v.target[1], v.target[2], v.target[3] FROM _gloss_target v
    WHERE (v.schema_name, v.part, v.object_name) = (r.schema_name, r.part, r.object_name)) x)
FROM reach;
-- 3. Which are due. A source's table is read from its files when a load was asked for, or when the call asks for
-- the table anew; what was appended stays: a changed build view appends nothing again, the next load reads
-- through it. A contract's table is built when the call asks for it anew or reaches it.
CREATE OR REPLACE TEMP TABLE _gloss_due AS
SELECT v.* EXCLUDE (asked) FROM _gloss_target v
WHERE CASE WHEN v.source THEN v.schema_name IN (FROM _gloss_loaded) OR (v.asked AND v.delivery <> 'append')
           ELSE v.asked OR (v.schema_name, v.part, v.object_name) IN (FROM _gloss_reach) END;
-- 4. The order: a table is filled after every table its view reads, through any views, that is filled here too:
-- the more of them, the later.
CREATE OR REPLACE TEMP TABLE _gloss_build AS
WITH RECURSIVE up(schema_name, part, object_name, in_schema, in_part, in_object) AS (
  SELECT d.schema_name, d.part, d.object_name, e.in_schema, e.in_part, e.in_object
  FROM _gloss_due d JOIN gloss.objects o USING (schema_name, part, object_name) JOIN gloss._lib.edge e ON e.view_id = o.object_id
  UNION
  SELECT u.schema_name, u.part, u.object_name, x.in_schema, x.in_part, x.in_object FROM up u, LATERAL (
    SELECT e.in_schema, e.in_part, e.in_object FROM gloss.objects o JOIN gloss._lib.edge e ON e.view_id = o.object_id
    WHERE (o.schema_name, o.part, o.object_name) = (u.in_schema, u.in_part, u.in_object)
    UNION ALL
    SELECT d.schema_name, d.part, d.object_name FROM _gloss_due d WHERE d.target = [u.in_schema, u.in_part, u.in_object]) x)
SELECT d.*, '_gloss_in_' || row_number() OVER (ORDER BY d.schema_name, d.part, d.object_name) AS delivered,
       (SELECT count(DISTINCT o.target) FROM up u JOIN _gloss_due o ON o.target = [u.in_schema, u.in_part, u.in_object]
        WHERE (u.schema_name, u.part, u.object_name) = (d.schema_name, d.part, d.object_name)) AS after
FROM _gloss_due d;
