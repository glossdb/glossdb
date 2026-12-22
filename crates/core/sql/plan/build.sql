-- The tables this call makes the server fill. A view's comment asks for the table (`table`), by what its source says a
-- delivery is: `full` (the whole table), `patch` (new and changed rows) or `append` (new rows). `key`: the stated key
-- of the table where it stands, on itself or on the view that fills it; only a patch is merged by it.
-- A contract's table is filled when the call reaches its view by rows. A source's is read from its files when a load was
-- asked for, or when the call itself gives the view other rows; what was appended stays: a changed build view appends nothing
-- again, the next load reads through it.
CREATE OR REPLACE TEMP TABLE _gloss_due AS
SELECT t.*, count(*) OVER (PARTITION BY t.destination) AS producers, coalesce(s.value->>'delivery', 'full') AS delivery, k.key,
       '_gloss_in_' || row_number() OVER (ORDER BY t.schema_name, t.part, t.object_name) AS delivered
FROM gloss_model.target t JOIN _gloss_reached r ON r.thing = t.producer
LEFT JOIN _gloss_key k ON [k.schema_name, '', k.object_name] = t.target AND len(k.key) > 0
LEFT JOIN _gloss_fact s ON s.property = 'source' AND s.object_name = '' AND s.schema_name = t.schema_name
WHERE r.by_rows AND (s.value IS NULL OR t.schema_name IN (FROM _gloss_loaded)
       OR (coalesce(s.value->>'delivery', 'full') <> 'append' AND t.producer IN (SELECT thing FROM _gloss_touched)));

-- Only builds due in this call can conflict or impose ordering. Follow reads to the
-- next table and then cross only its due producers. UNION terminates even on cycles.
CREATE OR REPLACE TEMP TABLE _gloss_build AS
WITH RECURSIVE direct AS MATERIALIZED (
  SELECT w.root, d.producer FROM gloss._lib.walk((SELECT list(producer) FROM _gloss_due), false, fills := false) w
  JOIN _gloss_due d ON d.destination = w.thing),
deps(root, producer) AS (
  FROM direct UNION SELECT p.root, d.producer FROM deps p JOIN direct d ON d.root = p.producer),
blocked AS (
  SELECT producer FROM _gloss_due WHERE producers > 1
  UNION SELECT producer FROM deps WHERE root = producer)
-- In a DAG each consumer has all its predecessor's ancestors plus that predecessor.
-- Sorting by the number of distinct ancestors puts every input before its consumer.
SELECT d.*, (SELECT count(*) FROM deps WHERE root = d.producer) AS predecessors,
       CASE WHEN producers > 1 THEN 'Multiple builds due for ' || gloss._lib.sql_name(target[1], target[2], target[3])
            WHEN d.producer IN (SELECT root FROM deps JOIN blocked USING (producer))
            THEN 'No safe load order: cyclic or conflicting builds.' END AS problem
FROM _gloss_due d;
