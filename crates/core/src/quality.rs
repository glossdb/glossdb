//! Reads on the lake's own records that every new lake starts with: the
//! views in `gloss`, and the checks among them in `gloss._checks`. They
//! are made in a call of the server's, so their lineage is known and a
//! check's result is kept up to date as the lake changes. They are the
//! server's, as all of `gloss` is; a team's own checks live in the
//! `_checks` of its own schemas. [`STATED`] is made first, then the
//! contract's reads, which read it, then [`READS`], which read the
//! contract's.

/// Why the server made the first of them, as the snapshot records it.
pub const STATED_REASON: &str =
    "the checks that follow from a stated fact, and every fact with what it rests on";

/// What follows from a stated fact, as one call: the checks the lake
/// runs once a relationship, a required column, allowed values, a
/// smallest or largest value, a pattern or a row count are stated, and
/// the read of every fact with what it rests on. Made
/// before the contract's reads, which read it.
pub const STATED: &str = r#"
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
  '{"check": {"rule": "every row of a stated relationship finds its row in the table it points to", "severity": "major"}, "reason": "a row without its other side drops out of a join or counts under nothing"}';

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
  '{"check": {"rule": "a column stated as required has a value in every row", "severity": "major"}, "reason": "what was agreed as always there is relied on without a guard"}';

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
  '{"check": {"rule": "a column with stated allowed values holds no other value", "severity": "major"}, "reason": "a code nobody listed has no agreed meaning, and what reads the column maps it to nothing"}';

-- a column with a stated smallest or largest value that holds a value
-- outside: the rows below and above, and the commonest of the values
CREATE VIEW gloss._checks.value_out_of_range AS
WITH s AS (
  SELECT * FROM gloss.statement WHERE key IN ('minimum', 'maximum') AND column_name IS NOT NULL
  QUALIFY row_number() OVER (PARTITION BY subject, key ORDER BY stated_at DESC) = 1),
m AS (
  SELECT *, snapshot_id AS taken FROM gloss.measurement
  WHERE measure IN ('values_below_minimum', 'values_above_maximum') AND part = ''
  QUALIFY row_number() OVER (PARTITION BY subject, measure ORDER BY snapshot_id DESC NULLS FIRST) = 1),
v AS (
  SELECT p.subject, p.measure,
         list({'value': p.part, 'rows': p.value::BIGINT} ORDER BY p.value DESC, p.part) AS found
  FROM gloss.measurement p JOIN m ON m.subject = p.subject AND m.measure = p.measure
   AND p.snapshot_id IS NOT DISTINCT FROM m.taken
  WHERE p.part <> '' GROUP BY 1, 2)
SELECT s.subject, s.key AS bound, s.value::JSON->>'$' AS stated, m.value::BIGINT AS rows_outside,
       v.found AS values_outside, m.error
FROM s JOIN m ON m.subject = s.subject
 AND m.measure = CASE s.key WHEN 'minimum' THEN 'values_below_minimum' ELSE 'values_above_maximum' END
LEFT JOIN v ON v.subject = m.subject AND v.measure = m.measure
JOIN gloss.catalog_columns k ON k.database_name = current_database()
 AND k.schema_name = s.schema_name AND k.table_name = s.object_name AND k.column_name = s.column_name
WHERE s.value IS NOT NULL AND (m.value > 0 OR m.error IS NOT NULL);
COMMENT ON VIEW gloss._checks.value_out_of_range IS
  '{"check": {"rule": "a column with a stated minimum or maximum holds no value below or above it", "severity": "major"}, "reason": "a value outside what was stated as possible is a fault of the source or of the reading, and it moves every sum and average it enters"}';

-- a column with a stated pattern that holds a value of another form
CREATE VIEW gloss._checks.value_not_matching AS
WITH s AS (
  SELECT * FROM gloss.statement WHERE key = 'pattern' AND column_name IS NOT NULL
  QUALIFY row_number() OVER (PARTITION BY subject ORDER BY stated_at DESC) = 1),
m AS (
  SELECT *, snapshot_id AS taken FROM gloss.measurement WHERE measure = 'values_not_matching' AND part = ''
  QUALIFY row_number() OVER (PARTITION BY subject ORDER BY snapshot_id DESC NULLS FIRST) = 1),
v AS (
  SELECT p.subject, list({'value': p.part, 'rows': p.value::BIGINT} ORDER BY p.value DESC, p.part) AS found
  FROM gloss.measurement p JOIN m ON m.subject = p.subject
   AND p.snapshot_id IS NOT DISTINCT FROM m.taken
  WHERE p.measure = 'values_not_matching' AND p.part <> '' GROUP BY 1)
SELECT s.subject, m.value::BIGINT AS rows_outside, v.found AS values_outside,
       s.value::JSON->>'$' AS pattern, m.error
FROM s JOIN m USING (subject) LEFT JOIN v USING (subject)
JOIN gloss.catalog_columns k ON k.database_name = current_database()
 AND k.schema_name = s.schema_name AND k.table_name = s.object_name AND k.column_name = s.column_name
WHERE s.value IS NOT NULL AND (m.value > 0 OR m.error IS NOT NULL);
COMMENT ON VIEW gloss._checks.value_not_matching IS
  '{"check": {"rule": "a column with a stated pattern holds no value of another form", "severity": "major"}, "reason": "a value of another form is read wrongly or not at all by what expects the form"}';

-- a table with a stated row count that has fewer or more rows
CREATE VIEW gloss._checks.row_count_outside AS
WITH s AS (
  SELECT * FROM gloss.statement
  WHERE key = 'row_count' AND object_name IS NOT NULL AND column_name IS NULL
  QUALIFY row_number() OVER (PARTITION BY subject ORDER BY stated_at DESC) = 1),
m AS (
  SELECT * FROM gloss.measurement WHERE measure = 'row_count' AND column_name IS NULL AND part = ''
  QUALIFY row_number() OVER (PARTITION BY subject ORDER BY snapshot_id DESC NULLS FIRST) = 1)
SELECT s.subject, m.value::BIGINT AS row_count,
       (s.value::JSON->>'minimum')::BIGINT AS minimum, (s.value::JSON->>'maximum')::BIGINT AS maximum
FROM s JOIN m USING (subject)
JOIN gloss.catalog_tables k ON k.database_name = current_database()
 AND k.schema_name = s.schema_name AND k.table_name = s.object_name
WHERE s.value IS NOT NULL
  AND (m.value < (s.value::JSON->>'minimum')::BIGINT OR m.value > (s.value::JSON->>'maximum')::BIGINT);
COMMENT ON VIEW gloss._checks.row_count_outside IS
  '{"check": {"rule": "a table with a stated row count has no fewer rows than its minimum and no more than its maximum", "severity": "major"}, "reason": "a table that is empty, cut short or doubled is used as if it were whole"}';

-- every stated fact as it stands, with what it rests on. `decided`: a
-- person stated it, or it rests on a person's decision on a question
-- that names it (or that put its table before them, `proposal`).
-- `measured`: a check of the lake's own watches it, or the server holds
-- it at every write (a key). `assumed`: an agent stated it and nothing
-- watches it. `holds` says whether a watched fact is true of the data
-- now. The facts that tell the server what to do with a view (`table`,
-- `load`, `check`, `measure`) claim nothing about the data and are not
-- listed.
CREATE VIEW gloss.fact_now AS
WITH newest AS (
  SELECT * FROM gloss.statement
  QUALIFY row_number() OVER (PARTITION BY subject, key ORDER BY stated_at DESC) = 1),
asked AS (
  SELECT d.id AS decision_id, q.subjects, q.proposal
  FROM gloss.decision d JOIN gloss.question q ON q.id = d.question_id
  WHERE d.actor_kind = 'person'),
stated AS (
  SELECT s.subject, s.key, s.value AS said, s.value::JSON AS value, s.reason, s.decision_id,
         s.actor_kind, s.actor, s.stated_at, [s.subject] AS names,
         NULL::VARCHAR AS relationship_id, NULL::VARCHAR[] AS from_columns
  FROM newest s
  WHERE s.value IS NOT NULL AND s.key NOT IN ('table', 'load', 'check', 'measure')
  UNION ALL
  SELECT r.from_table, 'relationship', NULL,
         json_object('from_columns', r.from_columns, 'to_table', r.to_table, 'to_columns', r.to_columns),
         r.note, r.decision_id, r.actor_kind, r.actor, r.stated_at,
         list_concat([r.from_table, r.to_table],
                     list_transform(r.from_columns, lambda c: r.from_table || '.' || c)),
         r.id, r.from_columns
  FROM gloss.relationship_now r WHERE r.to_table IS NOT NULL),
seen AS (
  SELECT f.*,
    (f.actor_kind = 'person'
     OR coalesce(list_has_any(a.subjects, f.names), false)
     OR coalesce(list_bool_or(list_transform(f.names,
          lambda n: n = a.proposal OR starts_with(n, a.proposal || '.'))), false)) AS decided,
    CASE f.key
      WHEN 'required' THEN f.said = 'true' AND EXISTS (
        SELECT 1 FROM gloss.measurement m
        WHERE m.subject = f.subject AND m.measure = 'null_values' AND m.part = '')
      WHEN 'allowed_values' THEN EXISTS (
        SELECT 1 FROM gloss.measurement m
        WHERE m.subject = f.subject AND m.measure = 'values_not_allowed' AND m.part = '')
      WHEN 'minimum' THEN EXISTS (
        SELECT 1 FROM gloss.measurement m
        WHERE m.subject = f.subject AND m.measure = 'values_below_minimum' AND m.part = '')
      WHEN 'maximum' THEN EXISTS (
        SELECT 1 FROM gloss.measurement m
        WHERE m.subject = f.subject AND m.measure = 'values_above_maximum' AND m.part = '')
      WHEN 'pattern' THEN EXISTS (
        SELECT 1 FROM gloss.measurement m
        WHERE m.subject = f.subject AND m.measure = 'values_not_matching' AND m.part = '')
      WHEN 'row_count' THEN EXISTS (
        SELECT 1 FROM gloss.measurement m
        WHERE m.subject = f.subject AND m.measure = 'row_count' AND m.part = '')
      WHEN 'relationship' THEN EXISTS (
        SELECT 1 FROM gloss.measurement m
        WHERE m.subject = f.subject AND m.measure = 'orphan_rows' AND m.part = f.relationship_id)
      WHEN 'key' THEN EXISTS (
        SELECT 1 FROM newest t
        WHERE t.subject = f.subject AND t.key = 'table' AND t.value IS NOT NULL)
       OR EXISTS (
        SELECT 1 FROM gloss.lineage l JOIN newest k ON k.subject = l.source AND k.key = 'key'
        WHERE l.subject = f.subject AND l.source_kind = 'query' AND k.value = f.said)
      ELSE false END AS watched,
    CASE f.key
      WHEN 'required' THEN EXISTS (
        SELECT 1 FROM gloss._checks.required_empty e WHERE e.subject = f.subject)
      WHEN 'allowed_values' THEN EXISTS (
        SELECT 1 FROM gloss._checks.value_not_allowed e WHERE e.subject = f.subject)
      WHEN 'minimum' THEN EXISTS (
        SELECT 1 FROM gloss._checks.value_out_of_range e
        WHERE e.subject = f.subject AND e.bound = 'minimum')
      WHEN 'maximum' THEN EXISTS (
        SELECT 1 FROM gloss._checks.value_out_of_range e
        WHERE e.subject = f.subject AND e.bound = 'maximum')
      WHEN 'pattern' THEN EXISTS (
        SELECT 1 FROM gloss._checks.value_not_matching e WHERE e.subject = f.subject)
      WHEN 'row_count' THEN EXISTS (
        SELECT 1 FROM gloss._checks.row_count_outside e WHERE e.subject = f.subject)
      WHEN 'relationship' THEN EXISTS (
        SELECT 1 FROM gloss._checks.relationship_orphans e
        WHERE e.from_table = f.subject AND e.from_columns = f.from_columns)
      ELSE false END AS broken
  FROM stated f LEFT JOIN asked a ON a.decision_id = f.decision_id)
SELECT subject, key, value, reason,
       CASE WHEN decided THEN 'decided' WHEN watched THEN 'measured' ELSE 'assumed' END AS basis,
       CASE WHEN watched THEN NOT broken END AS holds,
       decision_id, actor_kind, actor, stated_at
FROM seen;
"#;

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
  '{"check": {"rule": "every output is a table of a contract: of a schema that states its purpose", "severity": "major"}, "reason": "an output nobody agreed has no owner, no meaning a reader can rely on and no rule it is held to"}';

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

-- a contract as it stands, its facts side by side and not rolled into
-- one: its stated terms by what they rest on, which add up, and the
-- terms it needs and does not state; how many of the
-- terms the lake watches do not hold; its own checks that are not
-- green, by severity, and those nobody tested; what is not green on
-- the tables its own are built from, upstream: the checks there and the
-- watched facts that do not hold; the questions that wait for a person
-- about it or anything in it, a check or a step too, and since when
-- the oldest waits. What they add up to is its
-- owner's to say.
CREATE VIEW gloss.contract_state AS
WITH RECURSIVE built_from AS (
  SELECT DISTINCT schema_name || '.' || object_name AS table_name,
         source_schema || '.' || source_object AS source_table
  FROM gloss.lineage WHERE source_kind = 'column'),
upstream AS (
  SELECT contract, subject AS table_name FROM gloss.contract_subject WHERE stated_on = 'table'
  UNION
  SELECT u.contract, b.source_table FROM upstream u JOIN built_from b USING (table_name)),
source AS (
  SELECT contract, table_name FROM upstream
  WHERE table_name NOT IN (SELECT subject FROM gloss.contract_subject WHERE stated_on = 'table')),
upstream_checks AS (
  SELECT s.contract, count(DISTINCT k.check_view) AS red,
         count(DISTINCT k.check_view) FILTER (k.severity = 'critical') AS red_critical
  FROM source s JOIN built_from b ON b.source_table = s.table_name
  JOIN gloss.check_state k ON k.check_view = b.table_name
  WHERE (k.broken_rows > 0 OR k.error IS NOT NULL)
    AND regexp_replace(k.check_view, '\.[^.]+$', '') <> s.contract || '._checks'
  GROUP BY s.contract),
upstream_facts AS (
  SELECT s.contract, count(*) AS not_holding
  FROM source s JOIN gloss.fact_now f
    ON s.table_name = CASE f.key WHEN 'relationship' THEN f.subject
                                 ELSE regexp_replace(f.subject, '\.[^.]+$', '') END
  WHERE NOT f.holds GROUP BY s.contract),
terms AS (
  SELECT contract, count(*) FILTER (basis = 'decided') AS terms_decided,
         count(*) FILTER (basis = 'measured') AS terms_measured,
         count(*) FILTER (basis = 'assumed') AS terms_assumed,
         count(*) FILTER (NOT holds) AS terms_not_holding
  FROM gloss.term GROUP BY contract),
missing AS (
  SELECT contract, count(*) AS n FROM gloss._checks.item_open
  WHERE state = 'not stated' GROUP BY contract),
checks AS (
  SELECT c.contract, count(*) AS checks,
         count(*) FILTER (k.tested = 'untested') AS checks_untested,
         count(*) FILTER (k.broken_rows > 0 AND k.severity = 'critical') AS checks_red_critical,
         count(*) FILTER (k.broken_rows > 0 AND k.severity = 'major') AS checks_red_major,
         count(*) FILTER (k.broken_rows > 0 AND k.severity = 'minor') AS checks_red_minor,
         count(*) FILTER (k.error IS NOT NULL) AS checks_failed
  FROM gloss.contract c JOIN gloss.check_state k
    ON c.contract || '._checks' = regexp_replace(k.check_view, '\.[^.]+$', '')
  GROUP BY c.contract),
asked AS (
  SELECT c.contract, count(DISTINCT q.id) AS questions_open, min(q.stated_at) AS oldest_question_at
  FROM (SELECT id, stated_at,
               unnest(list_append(coalesce(subjects, []::VARCHAR[]), proposal)) AS about
        FROM gloss.question_open) q
  JOIN gloss.contract c ON q.about = c.contract OR starts_with(q.about, c.contract || '.')
  GROUP BY c.contract)
SELECT c.contract,
       coalesce(t.terms_decided, 0) AS terms_decided, coalesce(t.terms_measured, 0) AS terms_measured,
       coalesce(t.terms_assumed, 0) AS terms_assumed, coalesce(o.n, 0) AS terms_missing,
       coalesce(t.terms_not_holding, 0) AS terms_not_holding,
       coalesce(k.checks, 0) AS checks, coalesce(k.checks_untested, 0) AS checks_untested,
       coalesce(k.checks_red_critical, 0) AS checks_red_critical,
       coalesce(k.checks_red_major, 0) AS checks_red_major,
       coalesce(k.checks_red_minor, 0) AS checks_red_minor,
       coalesce(k.checks_failed, 0) AS checks_failed,
       coalesce(uc.red, 0) AS upstream_checks_red,
       coalesce(uc.red_critical, 0) AS upstream_checks_red_critical,
       coalesce(uf.not_holding, 0) AS upstream_facts_not_holding,
       coalesce(a.questions_open, 0) AS questions_open, a.oldest_question_at
FROM gloss.contract c
LEFT JOIN terms t USING (contract) LEFT JOIN missing o USING (contract)
LEFT JOIN checks k USING (contract) LEFT JOIN upstream_checks uc USING (contract)
LEFT JOIN upstream_facts uf USING (contract) LEFT JOIN asked a USING (contract);

-- a fact an agent assumed: no person decided it and nothing watches it
-- (gloss.fact_now). With what depends on it: the columns of outputs its
-- column, or the fact where a query reads it, flows into, and the
-- checks that read one of those; and whether a question is about it,
-- by the rule of a decision: the question names the fact's subject, or
-- put its table before a person column by column (`proposal`)
CREATE VIEW gloss.assumption AS
WITH RECURSIVE checks AS (
  SELECT DISTINCT s.subject AS view_name FROM gloss.statement s
  WHERE s.key = 'check'
    AND s.subject IN (SELECT schema_name || '.' || view_name FROM gloss.catalog_views
                      WHERE database_name = current_database())),
edge AS (
  SELECT DISTINCT source AS src, subject AS dst, query, role
  FROM gloss.lineage WHERE source_kind = 'column'),
assumed AS (SELECT * FROM gloss.fact_now WHERE basis = 'assumed'),
reach AS (
  SELECT subject, key, subject AS col FROM assumed
  UNION
  SELECT a.subject, a.key, l.subject FROM assumed a JOIN gloss.lineage l
    ON l.source_kind = 'fact' AND l.source = a.subject AND l.source_key = a.key AND l.role = 'value'
  WHERE l.query NOT IN (SELECT view_name FROM checks)
  UNION
  SELECT r.subject, r.key, e.dst FROM reach r JOIN edge e ON e.src = r.col AND e.role = 'value'
  WHERE e.query NOT IN (SELECT view_name FROM checks)),
out_column AS (
  SELECT o.table_name || '.' || c.column_name AS col
  FROM gloss.output o JOIN gloss.catalog_columns c ON c.database_name = current_database()
   AND c.schema_name || '.' || c.table_name = o.table_name),
read_by AS (
  SELECT r.subject, r.key, e.query FROM reach r JOIN edge e ON e.src = r.col
  UNION
  SELECT a.subject, a.key, l.query FROM assumed a JOIN gloss.lineage l
    ON l.source_kind = 'fact' AND l.source = a.subject AND l.source_key = a.key),
fed AS (
  SELECT r.subject, r.key, count(DISTINCT r.col) AS n
  FROM reach r JOIN out_column o USING (col) GROUP BY ALL),
checked AS (
  SELECT b.subject, b.key, count(DISTINCT b.query) AS n
  FROM read_by b JOIN checks k ON k.view_name = b.query GROUP BY ALL)
SELECT a.subject, a.key, a.value, a.reason,
       coalesce(f.n, 0) AS output_columns, coalesce(c.n, 0) AS checks,
       EXISTS (SELECT 1 FROM gloss.question q
               WHERE list_contains(coalesce(q.subjects, []::VARCHAR[]), a.subject)
                  OR a.subject = q.proposal OR starts_with(a.subject, q.proposal || '.')) AS asked,
       a.actor, a.stated_at
FROM assumed a LEFT JOIN fed f USING (subject, key) LEFT JOIN checked c USING (subject, key);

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
  '{"check": {"rule": "a load holds every line of its file", "severity": "major"}, "reason": "a line the reader could not type is in no table, and every total over the table is short by it"}';

"#;
