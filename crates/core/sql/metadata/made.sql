-- What a statement that creates something makes, by the engine's plan of it, before it runs: a schema of the lake (not a
-- part of one), a view, or a macro and whether the engine has a function of its name. A view has its query, as the engine's
-- parser has it, where that can name something of the lake without its schema. No row for anything else and for what is
-- temporary. A statement the engine does not take gives none: it says so itself.
WITH p AS MATERIALIZED (SELECT json_serialize_plan($1)->'plans'->0 AS p),
m AS MATERIALIZED (SELECT p->>'type' AS kind, from_json(p->'info'->'qualified_name'->'path', '["VARCHAR"]') AS path, p->'info'->'query' AS query FROM p)
SELECT CASE kind WHEN 'LOGICAL_CREATE_SCHEMA' THEN 'schema' WHEN 'LOGICAL_CREATE_VIEW' THEN 'view' ELSE 'macro' END AS kind,
       CASE kind WHEN 'LOGICAL_CREATE_SCHEMA' THEN path[2] ELSE path[-1] END AS name,
       CASE WHEN kind = 'LOGICAL_CREATE_VIEW' AND gloss._lib.unclear(query) THEN json_object('error', false, 'statements', json_array(query))::VARCHAR END AS query,
       CASE kind WHEN 'LOGICAL_CREATE_MACRO' THEN lower(path[-1]) IN (FROM gloss_model.function) ELSE false END AS taken
FROM m WHERE path[1] = 'lake' AND (kind IN ('LOGICAL_CREATE_VIEW', 'LOGICAL_CREATE_MACRO') OR (kind = 'LOGICAL_CREATE_SCHEMA' AND len(path) = 3));
