-- The schemas the stand-ins are in, a part after its schema.
SELECT 'CREATE SCHEMA IF NOT EXISTS ' || gloss._lib.ident(schema_name) || CASE part WHEN '' THEN '' ELSE '.' || gloss._lib.ident(part) END AS run
FROM gloss.schemas ORDER BY part <> '', run;
