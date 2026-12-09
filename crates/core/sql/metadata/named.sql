-- The schema a caller's statement has just made.
CREATE OR REPLACE TEMP TABLE _gloss_part AS SELECT getvariable('schema_name')::VARCHAR AS schema_name;
