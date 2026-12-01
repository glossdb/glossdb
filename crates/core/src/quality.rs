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

-- a loaded table that no query reads
CREATE VIEW gloss.load_not_read AS
SELECT DISTINCT l.subject AS table_name, l.source AS view_name
FROM gloss.lineage l
WHERE l.source_kind = 'query'
  AND EXISTS (SELECT 1 FROM gloss.lineage f WHERE f.query = l.source AND f.source_kind = 'file')
  AND NOT EXISTS (SELECT 1 FROM gloss.lineage e WHERE e.source_kind = 'column'
                    AND e.source_schema || '.' || e.source_object = l.subject);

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
"#;
