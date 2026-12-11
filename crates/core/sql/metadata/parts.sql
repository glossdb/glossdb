-- Generates the parts of each schema in _gloss_part that are the server's: `<schema>._gloss`, with the tables that
-- hold the metadata about it, and `<schema>._rows`, where the row views go. What is there already stays.
SELECT run FROM (
  SELECT schema_name, 0 AS position, 'CREATE SCHEMA IF NOT EXISTS ' || gloss._lib.ident(schema_name) || '._gloss' AS run FROM _gloss_part
  UNION ALL
  SELECT schema_name, 0, 'CREATE SCHEMA IF NOT EXISTS ' || gloss._lib.ident(schema_name) || '._rows' FROM _gloss_part
  UNION ALL
  SELECT p.schema_name, 1, 'CREATE TABLE IF NOT EXISTS ' || gloss._lib.sql_name(p.schema_name, '_gloss', m.table_name) || ' ('
         || list_transform(map_entries(m.columns), lambda e: gloss._lib.ident(e.key) || ' ' || e.value).list_aggr('string_agg', ', ') || ')'
  FROM _gloss_part p, gloss._lib.metadata() m)
ORDER BY schema_name, position, run;
