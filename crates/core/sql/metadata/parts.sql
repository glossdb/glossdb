-- Generates the part `<schema>._gloss` of each schema in _gloss_part, with the tables that hold the metadata
-- about it. What is there already stays.
SELECT run FROM (
  SELECT schema_name, 0 AS position, 'CREATE SCHEMA IF NOT EXISTS ' || gloss.ident(schema_name) || '._gloss' AS run FROM _gloss_part
  UNION ALL
  SELECT p.schema_name, 1, 'CREATE TABLE IF NOT EXISTS ' || gloss.sql_name(p.schema_name, '_gloss', m.table_name) || ' ('
         || list_transform(map_entries(m.columns), lambda e: gloss.ident(e.key) || ' ' || e.value).list_aggr('string_agg', ', ') || ')'
  FROM _gloss_part p, gloss.metadata() m)
ORDER BY schema_name, position, run;
