-- Generates the run of every check of the lake, a view in a `_checks` part: when the lake is opened, the server runs
-- each one and keeps its result (model/checked.sql).
SELECT schema_name, object_name, 'SELECT count(*) AS value FROM ' || gloss._lib.sql_name(schema_name, part, object_name) AS run
FROM gloss.objects WHERE kind = 'view' AND part = '_checks' ORDER BY ALL;
