-- What a view's comment asks the server to keep as a table: by what its source says a delivery is: `full` (the whole table), `patch` (new and changed rows) or `append` (new rows).
CREATE OR REPLACE TEMP TABLE _gloss_kept AS
WITH v AS (SELECT schema_name, part, object_name, max(value) FILTER (property = 'table') AS t, max(value) FILTER (property = 'key') AS k
           FROM _gloss_fact WHERE column_name = '' AND object_name <> '' GROUP BY ALL)
SELECT v.schema_name, v.part, v.object_name,
       CASE WHEN json_array_length(v.t) = 2 THEN [v.t->>0, '', v.t->>1] ELSE v.t::VARCHAR[] END AS target, v.k::VARCHAR[] AS key,
       coalesce(s.value->>'delivery', 'full') AS delivery, s.value IS NOT NULL AS source
FROM v LEFT JOIN _gloss_fact s ON s.property = 'source' AND s.object_name = '' AND s.schema_name = v.schema_name
WHERE v.t IS NOT NULL;
