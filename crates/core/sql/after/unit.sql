-- Generates the statement that names the sources and contracts this pass works on: of those it looks at, the ones
-- not up to date that read nothing which is itself not up to date. Each is asked by its name; what the pass does
-- not look at was up to date at the last finished pass and nothing happened in it since.
-- Two that read each other do not wait for each other: they are brought up to date in the same pass.
SELECT 'CREATE OR REPLACE TEMP TABLE _gloss_unit AS WITH x AS ('
       || coalesce((SELECT string_agg('FROM gloss.build_state(' || gloss.lit(schema_name) || ', since := getvariable(''mark''))', ' UNION ALL ' ORDER BY schema_name) FROM _gloss_candidate),
                   'SELECT NULL::VARCHAR AS schema_name, NULL::BIGINT AS built_snapshot_id, NULL::BIGINT AS changed_snapshot_id, true AS up_to_date WHERE false')
       || '), rd AS (SELECT DISTINCT schema_name, in_schema FROM gloss.reads WHERE in_schema <> schema_name AND schema_name IN (SELECT schema_name FROM x)) '
       || 'SELECT x.schema_name, x.built_snapshot_id, x.changed_snapshot_id FROM x WHERE NOT x.up_to_date AND NOT EXISTS ('
       || 'FROM rd JOIN x y ON y.schema_name = rd.in_schema WHERE rd.schema_name = x.schema_name AND NOT y.up_to_date '
       || 'AND NOT EXISTS (FROM rd back WHERE back.schema_name = y.schema_name AND back.in_schema = x.schema_name))' AS run;
