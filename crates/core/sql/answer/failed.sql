-- Generates the read of what the server could not do for the sources and contracts it worked on after this call: a
-- load the engine stopped, a row view it refused. The newest outcome of each. No statement where it worked on none.
SELECT 'SELECT kind, concat_ws(''.'', schema_name, nullif(part, ''''), object_name) AS name, error FROM ('
       || string_agg('FROM gloss.results(' || gloss._lib.lit(schema_name) || ')', ' UNION ALL ' ORDER BY schema_name)
       || ') WHERE error IS NOT NULL ORDER BY ALL' AS run
FROM _gloss_schema HAVING count(*) > 0;
