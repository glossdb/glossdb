-- The texts of the macros this transaction made, as queries: the engine lists them before the lake's record has them.
SELECT CASE function_type WHEN 'macro' THEN 'SELECT ' ELSE '' END || macro_definition AS run
FROM duckdb_functions() WHERE database_name = 'lake' AND macro_definition NOT IN (SELECT sql FROM __ducklake_metadata_lake.ducklake_macro_impl);
