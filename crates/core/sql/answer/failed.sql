-- What the server could not do: a load the engine stopped, a row view it refused. The newest outcome of each.
SELECT kind, concat_ws('.', schema_name, nullif(part, ''), object_name) AS name, error
FROM gloss.result_now WHERE error IS NOT NULL ORDER BY ALL;
