-- The tables this call makes the server fill. A view's comment asks for the table (`table`), by what its source says a
-- delivery is: `full` (the whole table), `patch` (new and changed rows) or `append` (new rows). `key`: the stated key
-- of the table where it stands, on itself or on the view that fills it; only a patch is merged by it.
-- A contract's table is filled when the call reaches its view by rows. A source's is read from its files when a load was
-- asked for, or when the call itself gives the view other rows; what was appended stays: a changed build view appends nothing
-- again, the next load reads through it.
CREATE OR REPLACE TEMP TABLE _gloss_due AS
SELECT t.*, coalesce(s.value->>'delivery', 'full') AS delivery, k.key,
       '_gloss_in_' || row_number() OVER (ORDER BY t.schema_name, t.part, t.object_name) AS delivered
FROM gloss_model.target t JOIN _gloss_reached r ON r.thing = t.producer
LEFT JOIN _gloss_key k ON [k.schema_name, '', k.object_name] = t.target AND len(k.key) > 0
LEFT JOIN _gloss_fact s ON s.property = 'source' AND s.object_name = '' AND s.schema_name = t.schema_name
WHERE r.by_rows AND (s.value IS NULL OR t.schema_name IN (FROM _gloss_loaded)
       OR (coalesce(s.value->>'delivery', 'full') <> 'append' AND t.producer IN (SELECT thing FROM _gloss_touched)));

-- Stop at each table. Only its due producer can be a predecessor. Unknown inputs are
-- considered after all other due tables, never before a potential input.
CREATE OR REPLACE TEMP TABLE _gloss_build AS
WITH RECURSIVE inputs AS MATERIALIZED (
  SELECT root, thing FROM gloss._lib.walk((SELECT list(producer) FROM _gloss_due), false, fills := false)
  UNION ALL SELECT producer, producer FROM _gloss_due),
uncertain AS (SELECT root FROM inputs JOIN gloss_model.issue USING (thing) WHERE state = 'unknown'),
predecessors AS (
  SELECT i.root, d.delivered AS needs FROM inputs i JOIN _gloss_due d ON d.destination = i.thing
  UNION SELECT u.root, d.delivered FROM uncertain u, _gloss_due d WHERE u.root <> d.producer),
steps AS MATERIALIZED (
  SELECT d.*, coalesce((SELECT list(needs) FROM predecessors WHERE root = d.producer), []) AS prerequisites
  FROM _gloss_due d),
-- Each iteration emits one whole wave. What remains when nothing is ready is ambiguous,
-- cyclic or downstream of a blocked table. The normal refusal path keeps its delivery whole.
waves(done, batch, depth) AS (
  SELECT []::VARCHAR[], []::VARCHAR[], 0
  UNION ALL
  SELECT list_concat(w.done, b.ready), b.ready, w.depth + 1
  FROM waves w, LATERAL (
    SELECT list(delivered) AS ready FROM steps s WHERE producers = 1 AND NOT list_contains(w.done, delivered)
      AND list_has_all(w.done, s.prerequisites)) b
  WHERE b.ready IS NOT NULL)
SELECT s.* EXCLUDE (prerequisites), w.depth,
       CASE WHEN producers > 1 THEN 'Multiple build views name this target: ' || gloss._lib.sql_name(target[1], target[2], target[3])
            WHEN w.depth IS NULL THEN 'No safe load order: a dependency is cyclic, ambiguous or unresolved.' END AS problem
FROM steps s LEFT JOIN (SELECT unnest(batch) AS delivered, depth FROM waves) w USING (delivered);
