-- What the passes after one call share, made once before the first pass.
-- The sources and contracts the passes worked on: empty before the first pass.
CREATE OR REPLACE TEMP TABLE _gloss_worked (schema_name VARCHAR);
-- The facts of each source and contract a pass worked on, read once in the call: the server's own work states none.
CREATE OR REPLACE TEMP TABLE _gloss_fact_all (schema_name VARCHAR, part VARCHAR, object_name VARCHAR, column_name VARCHAR, property VARCHAR, value JSON);
-- The stated key of each table and output, as the call left it.
CREATE OR REPLACE TEMP TABLE _gloss_key AS FROM gloss.key_now;
