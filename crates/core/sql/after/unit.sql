-- The sources and contracts this pass works on: not up to date, and reading nothing that is itself not up to date.
CREATE OR REPLACE TEMP TABLE _gloss_unit AS SELECT schema_name, built_snapshot_id, changed_snapshot_id FROM gloss.build_state WHERE NOT up_to_date AND NOT reads_out_of_date;
