-- Keeps the results of the checks the server just ran (`checked`, a JSON list), each in place of the result of its
-- earlier run, with the snapshot they read.
CREATE OR REPLACE TEMP TABLE _gloss_checked AS
SELECT unnest(getvariable('checked')::JSON::STRUCT(schema_name VARCHAR, object_name VARCHAR, rows_found BIGINT, error VARCHAR)[], recursive := true);
DELETE FROM gloss_model.check_result WHERE (schema_name, object_name) IN (SELECT (schema_name, object_name) FROM _gloss_checked);
INSERT INTO gloss_model.check_result
SELECT schema_name, object_name, rows_found, error, (SELECT id::BIGINT FROM lake.current_snapshot()) FROM _gloss_checked;
