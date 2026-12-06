-- What the comments on their schemas, tables and views ask the server to do.
CREATE OR REPLACE TEMP TABLE _gloss_fact AS FROM gloss.fact_now WHERE column_name = '' AND schema_name IN (SELECT schema_name FROM _gloss_unit);
