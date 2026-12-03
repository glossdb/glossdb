//! The schema `contract`: a data contract as the lake holds it, and the
//! reads on it that every new lake starts with.
//!
//! A contract is a schema of the lake that states `purpose`. Its tables
//! are its outputs, declared before they are built; its terms are stated
//! facts on the schema, on each table and on each column, so each has
//! its shape, its reason and the decision it rests on. Nothing else in
//! the server knows a contract: these are properties and views, made in
//! a call of the server's, in `gloss` and `gloss._checks`.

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
 ('minimum', '"VARCHAR"', 'On a column: the smallest value it may hold, a number or a date as the column''s type writes it.'),
 ('maximum', '"VARCHAR"', 'On a column: the largest value it may hold, a number or a date as the column''s type writes it.'),
 ('pattern', '"VARCHAR"', 'On a column: the form of its values, a regular expression every value matches somewhere; ^ and $ tie it to the whole value.'),
 ('row_count', '{"minimum":"BIGINT","maximum":"BIGINT"}', 'On a table: the fewest and the most rows it may have; null for a side without a limit.'),
 ('quality', '[{"rule":"VARCHAR","dimension":"VARCHAR","severity":"ENUM(''minor'',''major'',''critical'')"}]', 'A term of a data contract, on a table or a column of it: the rules it must hold, each with its dimension (accuracy, completeness, conformity, consistency, coverage, timeliness or uniqueness) and its severity: how much a broken row matters to those who read the output, minor, major or critical. Each rule becomes a check.');


-- what a contract states: the properties that are its terms, where each
-- is stated, and whether a contract is open without it
CREATE TABLE gloss.contract_item AS
SELECT * FROM (VALUES
  ('purpose', 'contract', true), ('usage', 'contract', true), ('limitations', 'contract', true),
  ('owner', 'contract', true), ('sla', 'contract', true), ('instructions', 'contract', true),
  ('constraints', 'contract', true),
  ('grain', 'table', true), ('key', 'table', true), ('quality', 'table', false),
  ('description', 'column', true), ('required', 'column', false), ('unit', 'column', false),
  ('allowed_values', 'column', false), ('quality', 'column', false),
  ('minimum', 'column', false), ('maximum', 'column', false), ('pattern', 'column', false),
  ('row_count', 'table', false)
) v(property, stated_on, needed);

-- a contract is a schema that states `purpose`
CREATE VIEW gloss.contract AS
SELECT subject AS contract FROM (
  SELECT subject, value FROM gloss.statement
  WHERE key = 'purpose' AND object_name IS NULL
  QUALIFY row_number() OVER (PARTITION BY subject ORDER BY stated_at DESC) = 1)
WHERE value IS NOT NULL;

-- what a contract covers: itself, its tables and their columns
CREATE VIEW gloss.contract_subject AS
SELECT c.contract, c.contract AS subject, 'contract' AS stated_on,
       NULL AS table_name, NULL AS column_name, NULL AS data_type, 0 AS position
FROM gloss.contract c
UNION ALL
SELECT c.contract, t.schema_name || '.' || t.table_name, 'table', t.table_name, NULL, NULL, 0
FROM gloss.contract c JOIN gloss.catalog_tables t
  ON t.database_name = current_database() AND t.schema_name = c.contract
UNION ALL
SELECT c.contract, k.schema_name || '.' || k.table_name || '.' || k.column_name, 'column',
       k.table_name, k.column_name, k.data_type, k.column_index
FROM gloss.contract c JOIN gloss.catalog_columns k
  ON k.database_name = current_database() AND k.schema_name = c.contract
JOIN gloss.catalog_tables t ON t.database_name = k.database_name AND t.schema_name = k.schema_name
 AND t.table_name = k.table_name;

-- the terms as they stand. A term is agreed when it is decided: a
-- person stated it, or it rests on a person's decision on a question
-- that names the term's subject (gloss.fact_now).
CREATE VIEW gloss.term AS
SELECT u.contract, u.subject, u.stated_on, u.table_name, u.column_name, f.key AS property,
       f.value, f.reason, f.decision_id, f.basis = 'decided' AS agreed, f.basis, f.holds,
       f.actor_kind, f.actor, f.stated_at
FROM gloss.contract_subject u
JOIN gloss.fact_now f ON f.subject = u.subject
JOIN gloss.contract_item i ON i.property = f.key AND i.stated_on = u.stated_on;

-- a term a contract needs and does not state, or states without its
-- owner's word
CREATE VIEW gloss._checks.item_open AS
SELECT u.contract, u.subject, i.property,
       CASE WHEN t.property IS NULL THEN 'not stated' WHEN t.decision_id IS NULL THEN 'stated, not agreed by a person'
            ELSE 'stated, and the question of its decision does not name it' END AS state
FROM gloss.contract_subject u
JOIN gloss.contract_item i ON i.stated_on = u.stated_on
LEFT JOIN gloss.term t ON t.subject = u.subject AND t.property = i.property
WHERE (i.needed AND t.property IS NULL) OR (t.property IS NOT NULL AND NOT t.agreed);
COMMENT ON VIEW gloss._checks.item_open IS
  '{"check": {"rule": "every term a contract needs is stated and rests on a decision of its owner", "severity": "major"}, "reason": "the owner agrees the contract, not the agent"}';

-- a table of a contract that no kept view fills
CREATE VIEW gloss._checks.table_not_built AS
SELECT u.contract, u.subject AS table_name FROM gloss.contract_subject u
WHERE u.stated_on = 'table'
  AND NOT EXISTS (SELECT 1 FROM gloss.lineage l
                  WHERE l.subject = u.subject AND l.source_kind = 'query');
COMMENT ON VIEW gloss._checks.table_not_built IS
  '{"check": {"rule": "every table of a contract holds the rows of a kept view", "severity": "major"}, "reason": "a declared table that nothing fills is an output its readers do not get"}';

-- each contract as a document of the Open Data Contract Standard 3.2
CREATE VIEW gloss.odcs AS
WITH term AS (SELECT * FROM gloss.term),
said AS (SELECT contract, property, value->>'$' AS said FROM term WHERE stated_on = 'contract'),
rules AS (
  SELECT t.subject,
         to_json(list(json_merge_patch('{}', json_object(
           'type', 'text', 'description', t.value->r.i->>'rule',
           'dimension', CASE WHEN t.value->r.i->>'dimension' IN ('accuracy', 'completeness',
             'conformity', 'consistency', 'coverage', 'timeliness', 'uniqueness')
             THEN t.value->r.i->>'dimension' END,
           'severity', t.value->r.i->>'severity')) ORDER BY r.i)) AS doc
  FROM term t, range(json_array_length(t.value)::BIGINT) r(i)
  WHERE t.property = 'quality' GROUP BY t.subject),
counted AS (
  SELECT t.subject, list_filter([
           CASE WHEN t.value->>'minimum' IS NOT NULL THEN json_object(
             'type', 'library', 'metric', 'rowCount',
             'mustBeGreaterOrEqualTo', (t.value->>'minimum')::BIGINT) END,
           CASE WHEN t.value->>'maximum' IS NOT NULL THEN json_object(
             'type', 'library', 'metric', 'rowCount',
             'mustBeLessOrEqualTo', (t.value->>'maximum')::BIGINT) END],
           lambda x: x IS NOT NULL) AS doc
  FROM term t WHERE t.property = 'row_count'),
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
           'logicalTypeOptions', (SELECT json_group_object(t.property, t.value) FROM term t
                                  WHERE t.subject = u.subject
                                    AND t.property IN ('minimum', 'maximum', 'pattern')
                                  HAVING count(*) > 0),
           'quality', (SELECT r.doc FROM rules r WHERE r.subject = u.subject))) AS doc
  FROM gloss.contract_subject u WHERE u.stated_on = 'column'),
tbl AS (
  SELECT u.contract, u.table_name,
         json_merge_patch('{}', json_object(
           'name', u.table_name, 'physicalName', u.subject,
           'physicalType', 'table', 'logicalType', 'object',
           'dataGranularityDescription', (SELECT t.value->>'$' FROM term t
                                          WHERE t.subject = u.subject AND t.property = 'grain'),
           'properties', (SELECT to_json(list(c.doc ORDER BY c.position)) FROM col c
                          WHERE c.contract = u.contract AND c.table_name = u.table_name),
           'quality', (SELECT CASE WHEN len(q) > 0 THEN to_json(q) END FROM (
                         SELECT list_concat(
                           coalesce((SELECT from_json(r.doc, '["JSON"]') FROM rules r
                                     WHERE r.subject = u.subject), []::JSON[]),
                           coalesce((SELECT n.doc FROM counted n
                                     WHERE n.subject = u.subject), []::JSON[])) AS q)))) AS doc
  FROM gloss.contract_subject u WHERE u.stated_on = 'table')
SELECT c.contract,
       json_merge_patch('{}', json_object(
         'apiVersion', 'v3.2.0', 'kind', 'DataContract',
         'id', regexp_replace(c.contract, '[^A-Za-z0-9_-]+', '_', 'g'),
         'name', c.contract, 'version', '1.0.0',
         'status', CASE WHEN EXISTS (SELECT 1 FROM gloss._checks.item_open o WHERE o.contract = c.contract)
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
FROM gloss.contract c;
"#;
