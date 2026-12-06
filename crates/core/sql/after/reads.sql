-- What the views of these sources and contracts read.
CREATE OR REPLACE TEMP TABLE _gloss_reads AS FROM gloss.reads WHERE schema_name IN (SELECT schema_name FROM _gloss_unit);
