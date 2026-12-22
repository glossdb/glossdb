-- The tables this call makes the server fill. A view's comment asks for the table (`table`), by what its source says a
-- delivery is: `full` (the whole table), `patch` (new and changed rows) or `append` (new rows). `key`: the stated key
-- of the table where it stands, on itself or on the view that fills it; only a patch is merged by it.
-- A contract's table is filled when the call reaches its view by rows. A source's is read from its files when a load was
-- asked for, or when the call itself gives the view other rows; what was appended stays: a changed build view appends nothing
-- again, the next load reads through it.
CREATE OR REPLACE TEMP TABLE _gloss_due AS
SELECT t.*, k.key, coalesce(s.value->>'delivery', 'full') AS delivery
FROM gloss_model.target t JOIN _gloss_reached r ON r.thing = t.producer
LEFT JOIN _gloss_key k ON [k.schema_name, '', k.object_name] = t.target AND len(k.key) > 0
LEFT JOIN _gloss_fact s ON s.property = 'source' AND s.object_name = '' AND s.schema_name = t.schema_name
WHERE r.by_rows AND (s.value IS NULL OR t.schema_name IN (FROM _gloss_loaded)
       OR (coalesce(s.value->>'delivery', 'full') <> 'append' AND t.producer IN (SELECT thing FROM _gloss_touched)));
-- The order: a table is filled after every table it depends on, through anything, that is filled here too: the more
-- of them, the later.
CREATE OR REPLACE TEMP TABLE _gloss_build AS
WITH above AS (SELECT u.root, count(*) AS tables FROM gloss._lib.walk((SELECT list(producer) FROM _gloss_due), false) u
               WHERE u.thing IN (SELECT destination FROM _gloss_due) GROUP BY 1)
SELECT d.*, '_gloss_in_' || row_number() OVER (ORDER BY d.schema_name, d.part, d.object_name) AS delivered, coalesce(a.tables, 0) AS after
FROM _gloss_due d LEFT JOIN above a ON a.root = d.producer;

-- A delivery check belongs to its source, even when it reads no table of the lake.
CREATE OR REPLACE TEMP TABLE _gloss_delivery AS
SELECT schema_name, part, object_name, schema_name IN (SELECT schema_name FROM _gloss_due) AS due
FROM _gloss_fact JOIN gloss._lib.check_views USING (schema_name, part, object_name)
WHERE column_name = '' AND property = 'check' AND gloss._lib.check_scope(value) = 'delivery';
