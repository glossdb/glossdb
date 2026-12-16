-- Whether the lake, this transaction's own among it, has a table or view of a name.
SELECT name FROM (SELECT database_name, table_name AS name FROM duckdb_tables() UNION ALL SELECT database_name, view_name FROM duckdb_views())
WHERE database_name = 'lake' AND lower(name) = lower($1) LIMIT 1;
