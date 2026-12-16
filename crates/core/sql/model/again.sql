-- What is read again, each by its place in `model_again`: its name, its kind (NULL: it is gone), the text of a view, and the
-- statement that makes a macro's stand-in. A view that can name nothing of the lake has no text here: its columns end there, and
-- to plan it the engine would open its files once more.
WITH a AS MATERIALIZED (SELECT unnest(getvariable('model_again')) AS thing, generate_subscripts(getvariable('model_again'), 1) AS place),
-- a macro in each of its forms, with the types and defaults of its parameters
p AS (SELECT macro_id, impl_id, string_agg(gloss._lib.ident(parameter_name) || CASE WHEN parameter_type = 'unknown' THEN '' ELSE ' ' || parameter_type END
             || CASE default_value_type WHEN 'unknown' THEN '' WHEN 'null' THEN ' := NULL' ELSE ' := ' || gloss._lib.lit(default_value) || '::' || default_value_type END, ', ' ORDER BY column_id) AS parameters
      FROM __ducklake_metadata_lake.ducklake_macro_parameters GROUP BY ALL),
m AS (SELECT i.macro_id, string_agg('(' || coalesce(p.parameters, '') || ') AS ' || CASE i.type WHEN 'table' THEN 'TABLE ' ELSE '' END || i.sql, ', ' ORDER BY i.impl_id) AS forms
      FROM __ducklake_metadata_lake.ducklake_macro_impl i LEFT JOIN p USING (macro_id, impl_id) GROUP BY 1)
SELECT a.place, gloss._lib.sql_name(a.thing.schema_name, a.thing.part, a.thing.object_name) AS name, a.thing.kind AS stands_as, o.kind,
       coalesce(CASE WHEN a.thing IN (SELECT thing FROM gloss_model.edge WHERE relationship = 'reads') OR gloss._lib.unclear(json_serialize_sql(v.sql)::JSON) THEN v.sql END, 'CREATE MACRO ' || gloss._lib.sql_name(a.thing.schema_name, a.thing.part, a.thing.object_name) || m.forms) AS query
FROM a LEFT JOIN gloss._lib.here o USING (thing)
LEFT JOIN __ducklake_metadata_lake.ducklake_view v ON o.kind = 'view' AND v.view_id = o.object_id AND v.end_snapshot IS NULL
LEFT JOIN m ON o.kind LIKE '% macro' AND m.macro_id = o.object_id
ORDER BY o.object_id;
