//! Reads on the lake's own records that every new lake starts with: the
//! views in `gloss`, and the checks among them in `gloss._checks`. They
//! are made in a call of the server's, so their lineage is known and a
//! check's result is kept up to date as the lake changes. They are the
//! server's, as all of `gloss` is; a team's own checks live in the
//! `_checks` of its own schemas. They read the contract's views, which
//! are made first.

/// Why the server made them, as the snapshot records it.
pub const REASON: &str = "the reads on the lake's own records that every lake starts with";

/// The reads, as one call.
pub const READS: &str = r#"

-- an output: a table of a contract, or a kept table that is no load
-- and that no kept table reads
CREATE VIEW gloss.output AS
WITH kept AS (
  SELECT DISTINCT l.subject AS table_name, l.source AS view_name,
         EXISTS (SELECT 1 FROM gloss.lineage f
                 WHERE f.query = l.source AND f.source_kind = 'file') AS is_load
  FROM gloss.lineage l WHERE l.source_kind = 'query'),
agreed AS (SELECT subject AS table_name, contract FROM gloss.contract_subject WHERE stated_on = 'table')
SELECT coalesce(a.table_name, k.table_name) AS table_name, k.view_name, a.contract
FROM kept k FULL JOIN agreed a USING (table_name)
WHERE a.table_name IS NOT NULL
   OR (NOT k.is_load
       AND NOT EXISTS (SELECT 1 FROM gloss.lineage e JOIN kept other ON other.view_name = e.query
                       WHERE e.source_kind = 'column'
                         AND e.source_schema || '.' || e.source_object = k.table_name));

-- an output that is in no contract
CREATE VIEW gloss._checks.output_without_contract AS
SELECT table_name, view_name FROM gloss.output WHERE contract IS NULL;
COMMENT ON VIEW gloss._checks.output_without_contract IS
  '{"check": {"rule": "every output is a table of a contract: of a schema that states its purpose"}, "reason": "an output nobody agreed has no owner, no meaning a reader can rely on and no rule it is held to"}';

-- a column of an output that decides the rows of no check, itself or
-- through the columns it flows into
CREATE VIEW gloss.column_without_check AS
WITH RECURSIVE checks AS (
  SELECT DISTINCT s.subject AS view_name FROM gloss.statement s
  WHERE s.key = 'check'
    AND s.subject IN (SELECT schema_name || '.' || view_name FROM gloss.catalog_views
                      WHERE database_name = current_database())),
edge AS (
  SELECT DISTINCT source AS src, subject AS dst, query, role
  FROM gloss.lineage WHERE source_kind = 'column'),
reach AS (
  SELECT src AS col, src AS at FROM edge
  UNION
  SELECT r.col, e.dst FROM reach r JOIN edge e ON e.src = r.at AND e.role = 'value'
  WHERE e.query NOT IN (SELECT view_name FROM checks))
SELECT o.table_name, c.column_name
FROM gloss.output o
JOIN gloss.catalog_columns c ON c.database_name = current_database()
 AND c.schema_name || '.' || c.table_name = o.table_name
WHERE NOT EXISTS (SELECT 1 FROM reach r JOIN edge e ON e.src = r.at AND e.role = 'rows'
                  JOIN checks k ON k.view_name = e.query
                  WHERE r.col = o.table_name || '.' || c.column_name);

-- a loaded table that no query reads and no relationship names
CREATE VIEW gloss.load_not_read AS
SELECT DISTINCT l.subject AS table_name, l.source AS view_name
FROM gloss.lineage l
WHERE l.source_kind = 'query'
  AND EXISTS (SELECT 1 FROM gloss.lineage f WHERE f.query = l.source AND f.source_kind = 'file')
  AND NOT EXISTS (SELECT 1 FROM gloss.lineage e WHERE e.source_kind = 'column'
                    AND e.source_schema || '.' || e.source_object = l.subject)
  AND NOT EXISTS (SELECT 1 FROM gloss.relationship r
                  WHERE r.to_table = l.subject OR r.from_table = l.subject);

-- a question no person has answered
CREATE VIEW gloss.question_open AS
SELECT q.id, q.subjects, q.question, q.form, q.proposal, q.actor, q.stated_at
FROM gloss.question q
WHERE NOT EXISTS (SELECT 1 FROM gloss.decision d WHERE d.question_id = q.id);

-- a fact an agent stated that rests on no decision and that no question
-- is about: neither its subject, nor a column of it, nor its table
CREATE VIEW gloss._checks.assumption_not_asked AS
WITH newest AS (
  SELECT * FROM gloss.statement
  QUALIFY row_number() OVER (PARTITION BY subject, key ORDER BY stated_at DESC) = 1),
there AS (
  SELECT schema_name, table_name AS object_name FROM gloss.catalog_tables
  WHERE database_name = current_database()
  UNION ALL
  SELECT schema_name, view_name FROM gloss.catalog_views WHERE database_name = current_database())
SELECT s.subject, s.key, s.value, s.reason, s.actor
FROM newest s
WHERE s.value IS NOT NULL AND s.actor_kind = 'agent' AND s.decision_id IS NULL
  AND s.key NOT IN ('table', 'key', 'load', 'check', 'measure')
  AND (s.object_name IS NULL
       OR EXISTS (SELECT 1 FROM there t
                  WHERE t.schema_name = s.schema_name AND t.object_name = s.object_name))
  AND NOT EXISTS (SELECT 1 FROM gloss.question q,
                         unnest(list_append(coalesce(q.subjects, []::VARCHAR[]), q.proposal)) u(about)
                  WHERE about = s.subject OR starts_with(about, s.subject || '.')
                     OR starts_with(s.subject, about || '.'));
COMMENT ON VIEW gloss._checks.assumption_not_asked IS
  '{"check": {"rule": "a fact an agent stated rests on a decision, or a question in gloss.question names its subject"}, "reason": "what an agent assumed and put to nobody is in the figures without a person knowing of it"}';

-- a column that tells the rows of its table apart: every value there,
-- none twice, as the newest measures have it
CREATE VIEW gloss.key_candidate AS
WITH m AS (
  SELECT * FROM gloss.measurement WHERE error IS NULL AND part = ''
  QUALIFY row_number() OVER (PARTITION BY subject, measure ORDER BY snapshot_id DESC NULLS FIRST) = 1),
t AS (SELECT subject AS table_name, value AS row_count FROM m
      WHERE measure = 'row_count' AND column_name IS NULL),
c AS (SELECT schema_name || '.' || object_name AS table_name, column_name,
             max(value) FILTER (measure = 'distinct_values') AS distinct_values,
             max(value) FILTER (measure = 'null_values') AS null_values
      FROM m WHERE column_name IS NOT NULL GROUP BY ALL)
SELECT c.table_name, c.column_name, t.row_count::BIGINT AS row_count
FROM c JOIN t USING (table_name)
JOIN gloss.catalog_columns k ON k.database_name = current_database()
 AND k.schema_name || '.' || k.table_name = c.table_name AND k.column_name = c.column_name
WHERE t.row_count > 1 AND c.distinct_values = t.row_count AND c.null_values = 0;

-- a relationship as it stands: the newest row for the same columns of
-- the same table; one that names no other table withdraws it
CREATE VIEW gloss.relationship_now AS
SELECT * FROM gloss.relationship
QUALIFY row_number() OVER (PARTITION BY from_table, from_columns ORDER BY stated_at DESC) = 1;

-- a stated relationship with rows that find no row on the other side
CREATE VIEW gloss._checks.relationship_orphans AS
WITH m AS (
  SELECT * FROM gloss.measurement WHERE measure = 'orphan_rows'
  QUALIFY row_number() OVER (PARTITION BY subject, part ORDER BY snapshot_id DESC NULLS FIRST) = 1)
SELECT r.from_table, r.from_columns, r.to_table, r.to_columns, m.value::BIGINT AS orphan_rows, m.error
FROM gloss.relationship_now r JOIN m ON m.subject = r.from_table AND m.part = r.id
WHERE r.to_table IS NOT NULL AND (m.value > 0 OR m.error IS NOT NULL);
COMMENT ON VIEW gloss._checks.relationship_orphans IS
  '{"check": {"rule": "every row of a stated relationship finds its row in the table it points to"}, "reason": "a row without its other side drops out of a join or counts under nothing"}';

-- a load whose reader left lines of the file out
CREATE VIEW gloss._checks.load_rejected_rows AS
WITH m AS (
  SELECT * FROM gloss.measurement WHERE measure = 'rejected_rows'
  QUALIFY row_number() OVER (PARTITION BY subject ORDER BY snapshot_id DESC NULLS FIRST) = 1)
SELECT m.subject AS table_name, m.value::BIGINT AS rejected_rows
FROM m JOIN gloss.catalog_tables k ON k.database_name = current_database()
 AND k.schema_name || '.' || k.table_name = m.subject
WHERE m.value > 0;
COMMENT ON VIEW gloss._checks.load_rejected_rows IS
  '{"check": {"rule": "a load holds every line of its file"}, "reason": "a line the reader could not type is in no table, and every total over the table is short by it"}';

-- a column stated as required that has empty values
CREATE VIEW gloss._checks.required_empty AS
WITH s AS (
  SELECT * FROM gloss.statement WHERE key = 'required' AND column_name IS NOT NULL
  QUALIFY row_number() OVER (PARTITION BY subject ORDER BY stated_at DESC) = 1),
m AS (
  SELECT * FROM gloss.measurement WHERE measure = 'null_values' AND part = ''
  QUALIFY row_number() OVER (PARTITION BY subject ORDER BY snapshot_id DESC NULLS FIRST) = 1)
SELECT s.subject, m.value::BIGINT AS empty_rows
FROM s JOIN m USING (subject)
JOIN gloss.catalog_columns k ON k.database_name = current_database()
 AND k.schema_name = s.schema_name AND k.table_name = s.object_name AND k.column_name = s.column_name
WHERE s.value = 'true' AND m.value > 0;
COMMENT ON VIEW gloss._checks.required_empty IS
  '{"check": {"rule": "a column stated as required has a value in every row"}, "reason": "what was agreed as always there is relied on without a guard"}';

-- a column with stated allowed values that holds another: the rows
-- outside, and the commonest of the values with their rows
CREATE VIEW gloss._checks.value_not_allowed AS
WITH s AS (
  SELECT * FROM gloss.statement WHERE key = 'allowed_values' AND column_name IS NOT NULL
  QUALIFY row_number() OVER (PARTITION BY subject ORDER BY stated_at DESC) = 1),
m AS (
  SELECT *, snapshot_id AS taken FROM gloss.measurement WHERE measure = 'values_not_allowed' AND part = ''
  QUALIFY row_number() OVER (PARTITION BY subject ORDER BY snapshot_id DESC NULLS FIRST) = 1),
v AS (
  SELECT p.subject, list({'value': p.part, 'rows': p.value::BIGINT} ORDER BY p.value DESC, p.part) AS found
  FROM gloss.measurement p JOIN m ON m.subject = p.subject
   AND p.snapshot_id IS NOT DISTINCT FROM m.taken
  WHERE p.measure = 'values_not_allowed' AND p.part <> '' GROUP BY 1)
SELECT s.subject, m.value::BIGINT AS rows_outside, v.found AS values_outside, s.value AS allowed_values, m.error
FROM s JOIN m USING (subject) LEFT JOIN v USING (subject)
JOIN gloss.catalog_columns k ON k.database_name = current_database()
 AND k.schema_name = s.schema_name AND k.table_name = s.object_name AND k.column_name = s.column_name
WHERE s.value IS NOT NULL AND (m.value > 0 OR m.error IS NOT NULL);
COMMENT ON VIEW gloss._checks.value_not_allowed IS
  '{"check": {"rule": "a column with stated allowed values holds no other value"}, "reason": "a code nobody listed has no agreed meaning, and what reads the column maps it to nothing"}';
"#;
