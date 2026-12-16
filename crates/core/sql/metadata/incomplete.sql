-- Of the calls given (`["<schema>", …, "<name>"]`, as written) those of a macro of the lake, this transaction's own among
-- them, without its schema. `k.f()` is one too, where `k` is a column: the engine reads it as `f(k)`.
WITH m AS MATERIALIZED (SELECT schema_name, function_name FROM duckdb_functions() WHERE database_name = 'lake')
SELECT function_name AS name FROM (SELECT unnest(from_json($1, '["JSON"]')) AS c) JOIN m ON lower(function_name) = lower(c->>-1)
WHERE (lower(c->>-2), lower(c->>-1)) NOT IN (SELECT (lower(schema_name), lower(function_name)) FROM m) LIMIT 1;
