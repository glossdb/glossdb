-- Generates the read of what the server could not do for the sources and contracts it worked on after this call: a
-- load the engine stopped, a row view it refused. The newest outcome of each. No statement where it worked on none.
-- And a load that was asked for where no build view names a table to fill: it read no file.
SELECT 'SELECT kind, concat_ws(''.'', schema_name, nullif(part, ''''), object_name) AS name, error FROM ('
       || string_agg('FROM gloss.results(' || gloss._lib.lit(schema_name) || ')', ' UNION ALL ' ORDER BY schema_name)
       || ') WHERE error IS NOT NULL ORDER BY ALL' AS run
FROM _gloss_schema HAVING count(*) > 0
UNION ALL
SELECT 'SELECT ''load'' AS kind, ' || gloss._lib.lit(schema_name) || ' AS name, ' || gloss._lib.lit('No file was loaded: no view in ' || schema_name
       || '._build names the table it loads in its comment, {"table": ["' || schema_name || '", "<table>"]}.') || ' AS error'
FROM _gloss_loaded WHERE schema_name NOT IN (SELECT schema_name FROM _gloss_due);
