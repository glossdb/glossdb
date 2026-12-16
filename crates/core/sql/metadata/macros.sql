-- The macros this transaction made, each with its text as a query and whether the engine has a function of its name: the
-- engine lists them before the lake's record has them.
SELECT function_name AS name, CASE function_type WHEN 'macro' THEN 'SELECT ' ELSE '' END || macro_definition AS query,
       lower(function_name) IN (FROM gloss_model.function) AS taken
FROM duckdb_functions() WHERE database_name = 'lake'
 AND (function_name, macro_definition) NOT IN (SELECT (macro_name, sql) FROM __ducklake_metadata_lake.ducklake_macro JOIN __ducklake_metadata_lake.ducklake_macro_impl USING (macro_id));
