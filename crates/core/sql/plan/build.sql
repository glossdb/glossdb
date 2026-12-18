-- The tables this call makes the server fill. A view's comment asks for the table (`table`), by what its source says a
-- delivery is: `full` (the whole table), `patch` (new and changed rows) or `append` (new rows). `key`: the stated key
-- of the table, on itself or on the view that fills it, chosen as the row view chooses it; only a patch is merged by it.
-- A contract's table is filled when the call reaches its view by rows. A source's is read from its files when a load was
-- asked for, or when the call itself gives the view other rows; what was appended stays: a changed build view appends nothing
-- again, the next load reads through it.
CREATE OR REPLACE TEMP TABLE _gloss_due AS
WITH f AS (SELECT schema_name, part, object_name, gloss._lib.asked(max(value) FILTER (property = 'table')) AS t
           FROM _gloss_fact WHERE column_name = '' AND object_name <> '' GROUP BY ALL)
SELECT f.schema_name, f.part, f.object_name, CASE WHEN o.thing IS NULL THEN [f.t.schema_name, f.t.part, f.t.object_name] ELSE [o.schema_name, o.part, o.object_name] END AS target,
       (SELECT arg_min(k.key, list_sort(k.key)::VARCHAR) FROM _gloss_key k
        WHERE f.t.part = '' AND len(k.key) > 0 AND (lower(k.schema_name), lower(k.object_name)) = (lower(f.t.schema_name), lower(f.t.object_name))) AS key,
       coalesce(s.value->>'delivery', 'full') AS delivery
FROM f JOIN _gloss_reached r USING (schema_name, part, object_name)
-- the table as the lake spells it, where it is there
LEFT JOIN gloss._lib.here o ON o.thing = gloss._lib.thing(f.t.schema_name, f.t.part, f.t.object_name, 'table')
LEFT JOIN _gloss_fact s ON s.property = 'source' AND s.object_name = '' AND s.schema_name = f.schema_name
WHERE f.t IS NOT NULL AND r.kind = 'view' AND r.by_rows
  AND (s.value IS NULL OR f.schema_name IN (FROM _gloss_loaded)
       OR (coalesce(s.value->>'delivery', 'full') <> 'append' AND r.thing IN (SELECT thing FROM _gloss_touched)));
-- The order: a table is filled after every table it depends on, through anything, that is filled here too: the more
-- of them, the later.
CREATE OR REPLACE TEMP TABLE _gloss_build AS
SELECT d.*, '_gloss_in_' || row_number() OVER (ORDER BY d.schema_name, d.part, d.object_name) AS delivered,
       (SELECT count(*) FROM gloss.upstream(d.schema_name, d.object_name, of_part := d.part, of_kind := 'table') u
        WHERE [u.schema_name, u.part, u.object_name] IN (SELECT target FROM _gloss_due)) AS after
FROM _gloss_due d;
