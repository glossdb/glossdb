//! The schema `contract`: a data contract as the lake holds it, and the
//! reads on it that every new lake starts with.
//!
//! A contract is a schema of the lake that states `purpose`. Its tables
//! are its outputs, declared before they are built; its terms are stated
//! facts on the schema, on each table and on each column, so each has
//! its shape, its reason and the decision it rests on. Nothing else in
//! the server knows a contract: these are properties and views, made in
//! a call of the server's, and a team changes them.

/// The schema these reads are in.
pub const CONTRACT: &str = "contract";

/// Why the server made them, as the snapshot records it.
pub const REASON: &str =
    "the terms of a data contract and the reads on them that every lake starts with";

/// The properties and the reads, as one call.
pub const READS: &str = r#"
INSERT INTO gloss.property (name, shape, description) VALUES
 ('purpose', '"VARCHAR"', 'A term of a data contract, on its schema: what the output is for, in its owner''s words. A schema that states it is a contract, and every table in it is an output.'),
 ('usage', '"VARCHAR"', 'A term of a data contract, on its schema: who reads the output and what they do with it.'),
 ('limitations', '"VARCHAR"', 'A term of a data contract, on its schema: what the output does not cover and must not be used for.'),
 ('owner', '"VARCHAR"', 'A term of a data contract, on its schema: who owns the output and decides on it.'),
 ('sla', '{"frequency":"VARCHAR","latency":"VARCHAR"}', 'A term of a data contract, on its schema: how often the output is refreshed and how old its newest data may be.'),
 ('instructions', '"VARCHAR"', 'A term of a data contract, on its schema: what an agent that answers from the output must know to use it right.'),
 ('constraints', '["VARCHAR"]', 'A term of a data contract, on its schema: what an agent must not do with the output.'),
 ('grain', '"VARCHAR"', 'A term of a data contract, on a table of it: what one row is.'),
 ('description', '"VARCHAR"', 'A term of a data contract, on a column of one of its tables: what the column means, in the words its owner uses.'),
 ('required', '"BOOLEAN"', 'A term of a data contract, on a column: whether every row has a value.'),
 ('unit', '"VARCHAR"', 'On a column: the unit its numbers are in.'),
 ('allowed_values', '["VARCHAR"]', 'On a column: the values it may hold.'),
 ('quality', '[{"rule":"VARCHAR","dimension":"VARCHAR"}]', 'A term of a data contract, on a table or a column of it: the rules it must hold, each with its dimension: accuracy, completeness, conformity, consistency, coverage, timeliness or uniqueness. Each rule becomes a check.');

CREATE SCHEMA contract;

-- what a contract states: the properties that are its terms, where each
-- is stated, and whether a contract is open without it
CREATE TABLE contract.item AS
SELECT * FROM (VALUES
  ('purpose', 'contract', true), ('usage', 'contract', true), ('limitations', 'contract', true),
  ('owner', 'contract', true), ('sla', 'contract', true), ('instructions', 'contract', true),
  ('constraints', 'contract', true),
  ('grain', 'table', true), ('key', 'table', true), ('quality', 'table', false),
  ('description', 'column', true), ('required', 'column', false), ('unit', 'column', false),
  ('allowed_values', 'column', false), ('quality', 'column', false)
) v(property, stated_on, needed);

-- a contract is a schema that states `purpose`
CREATE VIEW contract.contract AS
SELECT subject AS contract FROM (
  SELECT subject, value FROM gloss.statement
  WHERE key = 'purpose' AND object_name IS NULL
  QUALIFY row_number() OVER (PARTITION BY subject ORDER BY stated_at DESC) = 1)
WHERE value IS NOT NULL;

-- what a contract covers: itself, its tables and their columns
CREATE VIEW contract.subject AS
SELECT c.contract, c.contract AS subject, 'contract' AS stated_on,
       NULL AS table_name, NULL AS column_name, NULL AS data_type, 0 AS position
FROM contract.contract c
UNION ALL
SELECT c.contract, t.schema_name || '.' || t.table_name, 'table', t.table_name, NULL, NULL, 0
FROM contract.contract c JOIN gloss.catalog_tables t
  ON t.database_name = current_database() AND t.schema_name = c.contract
UNION ALL
SELECT c.contract, k.schema_name || '.' || k.table_name || '.' || k.column_name, 'column',
       k.table_name, k.column_name, k.data_type, k.column_index
FROM contract.contract c JOIN gloss.catalog_columns k
  ON k.database_name = current_database() AND k.schema_name = c.contract
JOIN gloss.catalog_tables t ON t.database_name = k.database_name AND t.schema_name = k.schema_name
 AND t.table_name = k.table_name;

-- the terms as they stand. A term is agreed when a person stated it, or
-- when it rests on a person's decision on a question that names the
-- term's subject, or that put the subject's table before them column by
-- column (`proposal`): a decision on another subject says nothing
-- about it.
CREATE VIEW contract.term AS
WITH newest AS (
  SELECT * FROM gloss.statement
  QUALIFY row_number() OVER (PARTITION BY subject, key ORDER BY stated_at DESC) = 1),
asked AS (
  SELECT d.id AS decision_id, q.subjects, q.proposal
  FROM gloss.decision d JOIN gloss.question q ON q.id = d.question_id
  WHERE d.actor_kind = 'person')
SELECT u.contract, u.subject, u.stated_on, u.table_name, u.column_name, s.key AS property,
       s.value::JSON AS value, s.reason, s.decision_id,
       (s.actor_kind = 'person' OR coalesce(list_contains(a.subjects, u.subject), false)
        OR coalesce(u.subject = a.proposal OR starts_with(u.subject, a.proposal || '.'), false)) AS agreed,
       s.actor_kind, s.actor, s.stated_at
FROM contract.subject u
JOIN newest s ON s.subject = u.subject AND s.value IS NOT NULL
JOIN contract.item i ON i.property = s.key AND i.stated_on = u.stated_on
LEFT JOIN asked a ON a.decision_id = s.decision_id;

-- a term a contract needs and does not state, or states without its
-- owner's word
CREATE VIEW contract.item_open AS
SELECT u.contract, u.subject, i.property,
       CASE WHEN t.property IS NULL THEN 'not stated' WHEN t.decision_id IS NULL THEN 'stated, not agreed by a person'
            ELSE 'stated, and the question of its decision does not name it' END AS state
FROM contract.subject u
JOIN contract.item i ON i.stated_on = u.stated_on
LEFT JOIN contract.term t ON t.subject = u.subject AND t.property = i.property
WHERE (i.needed AND t.property IS NULL) OR (t.property IS NOT NULL AND NOT t.agreed);
COMMENT ON VIEW contract.item_open IS
  '{"check": {"rule": "every term a contract needs is stated and rests on a decision of its owner"}, "reason": "the owner agrees the contract, not the agent"}';

-- a table of a contract that no kept view fills
CREATE VIEW contract.table_not_built AS
SELECT u.contract, u.subject AS table_name FROM contract.subject u
WHERE u.stated_on = 'table'
  AND NOT EXISTS (SELECT 1 FROM gloss.lineage l
                  WHERE l.subject = u.subject AND l.source_kind = 'query');
COMMENT ON VIEW contract.table_not_built IS
  '{"check": {"rule": "every table of a contract holds the rows of a kept view"}, "reason": "a declared table that nothing fills is an output its readers do not get"}';

-- each contract as a document of the Open Data Contract Standard 3.2
CREATE VIEW contract.odcs AS
WITH term AS (SELECT * FROM contract.term),
said AS (SELECT contract, property, value->>'$' AS said FROM term WHERE stated_on = 'contract'),
rules AS (
  SELECT t.subject,
         to_json(list(json_merge_patch('{}', json_object(
           'type', 'text', 'description', t.value->r.i->>'rule',
           'dimension', CASE WHEN t.value->r.i->>'dimension' IN ('accuracy', 'completeness',
             'conformity', 'consistency', 'coverage', 'timeliness', 'uniqueness')
             THEN t.value->r.i->>'dimension' END)) ORDER BY r.i)) AS doc
  FROM term t, range(json_array_length(t.value)::BIGINT) r(i)
  WHERE t.property = 'quality' GROUP BY t.subject),
col AS (
  SELECT u.contract, u.table_name, u.position,
         json_merge_patch('{}', json_object(
           'name', u.column_name, 'physicalType', u.data_type,
           'logicalType', CASE WHEN u.data_type LIKE '%[]' THEN 'array'
                               WHEN u.data_type LIKE 'BOOL%' THEN 'boolean'
                               WHEN u.data_type LIKE 'TIMESTAMP%' THEN 'timestamp'
                               WHEN u.data_type LIKE 'DATE%' THEN 'date'
                               WHEN u.data_type LIKE 'TIME%' THEN 'time'
                               WHEN u.data_type LIKE '%INT%' THEN 'integer'
                               WHEN u.data_type LIKE 'DOUBLE%' OR u.data_type LIKE 'FLOAT%'
                                 OR u.data_type LIKE 'DECIMAL%' OR u.data_type LIKE 'REAL%' THEN 'number'
                               WHEN u.data_type LIKE 'STRUCT%' THEN 'object'
                               ELSE 'string' END,
           'required', coalesce((SELECT (t.value->>'$')::BOOLEAN FROM term t
                                 WHERE t.subject = u.subject AND t.property = 'required'), false),
           'description', (SELECT t.value->>'$' FROM term t
                           WHERE t.subject = u.subject AND t.property = 'description'),
           'primaryKey', (SELECT CASE WHEN list_contains(t.value::VARCHAR[], u.column_name) THEN true END
                          FROM term t WHERE t.contract = u.contract AND t.table_name = u.table_name
                            AND t.stated_on = 'table' AND t.property = 'key'),
           'primaryKeyPosition', (SELECT list_position(t.value::VARCHAR[], u.column_name)
                                  FROM term t WHERE t.contract = u.contract
                                    AND t.table_name = u.table_name
                                    AND t.stated_on = 'table' AND t.property = 'key'),
           'customProperties', (SELECT json_array(json_object('property', 'unit', 'value', t.value->>'$'))
                                FROM term t WHERE t.subject = u.subject AND t.property = 'unit'),
           'enum', (SELECT to_json(list_transform(list_distinct(t.value::VARCHAR[]),
                                                  lambda v: json_object('value', v)))
                    FROM term t WHERE t.subject = u.subject AND t.property = 'allowed_values'),
           'quality', (SELECT r.doc FROM rules r WHERE r.subject = u.subject))) AS doc
  FROM contract.subject u WHERE u.stated_on = 'column'),
tbl AS (
  SELECT u.contract, u.table_name,
         json_merge_patch('{}', json_object(
           'name', u.table_name, 'physicalName', u.subject,
           'physicalType', 'table', 'logicalType', 'object',
           'dataGranularityDescription', (SELECT t.value->>'$' FROM term t
                                          WHERE t.subject = u.subject AND t.property = 'grain'),
           'properties', (SELECT to_json(list(c.doc ORDER BY c.position)) FROM col c
                          WHERE c.contract = u.contract AND c.table_name = u.table_name),
           'quality', (SELECT r.doc FROM rules r WHERE r.subject = u.subject))) AS doc
  FROM contract.subject u WHERE u.stated_on = 'table')
SELECT c.contract,
       json_merge_patch('{}', json_object(
         'apiVersion', 'v3.2.0', 'kind', 'DataContract',
         'id', regexp_replace(c.contract, '[^A-Za-z0-9_-]+', '_', 'g'),
         'name', c.contract, 'version', '1.0.0',
         'status', CASE WHEN EXISTS (SELECT 1 FROM contract.item_open o WHERE o.contract = c.contract)
                        THEN 'draft' ELSE 'active' END,
         'description', json_object(
           'purpose', (SELECT said FROM said x WHERE x.contract = c.contract AND x.property = 'purpose'),
           'usage', (SELECT said FROM said x WHERE x.contract = c.contract AND x.property = 'usage'),
           'limitations', (SELECT said FROM said x
                           WHERE x.contract = c.contract AND x.property = 'limitations')),
         'team', (SELECT json_object('members', json_array(json_object('username', said, 'role', 'owner')))
                  FROM said x WHERE x.contract = c.contract AND x.property = 'owner'),
         'schema', (SELECT to_json(list(d.doc ORDER BY d.table_name)) FROM tbl d
                    WHERE d.contract = c.contract),
         'slaProperties', (SELECT json_array(
                               json_object('property', 'frequency', 'value', t.value->>'frequency'),
                               json_object('property', 'latency', 'value', t.value->>'latency'))
                           FROM term t WHERE t.contract = c.contract AND t.property = 'sla'),
         'context', json_object(
           'instructions', (SELECT said FROM said x
                            WHERE x.contract = c.contract AND x.property = 'instructions'),
           'constraints', (SELECT to_json(list_transform(t.value::VARCHAR[],
                                                         lambda k: json_object('constraint', k)))
                           FROM term t WHERE t.contract = c.contract AND t.property = 'constraints')))) AS document
FROM contract.contract c;
"#;
