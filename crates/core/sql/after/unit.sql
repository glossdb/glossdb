-- The sources and contracts this pass works on: not current, and reading nothing that is itself not current.
CREATE OR REPLACE TEMP TABLE _gloss_unit AS SELECT schema_name, last_run, changed FROM gloss.unit WHERE NOT current AND NOT waits;
