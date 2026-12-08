-- What DuckLake has no place for. Insert only. Who, when and why of a row are its snapshot's.
-- Written by people and agents.
CREATE TABLE gloss.schema_comment (schema_name VARCHAR, comment JSON);       -- DuckLake takes no comment on a schema
CREATE TABLE gloss.property (name VARCHAR, shape VARCHAR, description VARCHAR);  -- shape: the JSON types a value may have
INSERT INTO gloss.property VALUES
  ('description', 'VARCHAR', 'what it means'), ('unit', 'VARCHAR', 'the unit of a number'), ('grain', 'VARCHAR', 'what one row is'),
  ('key', 'ARRAY', 'the columns that identify a row'),
  ('role', 'VARCHAR', 'on a table: fact, dimension or bridge; on a column: key, measure, dimension, time or attribute'),
  ('fact_type', 'VARCHAR', 'on a fact: transaction, periodic snapshot or accumulating snapshot'),
  ('additivity', 'VARCHAR', 'on a measure: additive, semi-additive, ratio or non-additive'),
  ('validity', 'OBJECT', 'on a table that keeps history: the columns a row holds from and to, {"from": c, "to": c}'),
  ('hierarchy', 'ARRAY', 'on a dimension: its columns from the finest level to the coarsest'),
  ('codes', 'OBJECT', 'on a column of codes: what each code means, {"<code>": "<meaning>"}'),
  ('empty_means', 'VARCHAR', 'what an empty value says: unknown, not applicable, zero or not yet'),
  ('derivation', 'VARCHAR', 'how a value is made from what was delivered: a conversion, a mapping, a formula'),
  ('classification', 'VARCHAR', 'how sensitive a column is: public, internal, confidential or personal'), ('owner', 'VARCHAR', 'who decides'), ('purpose', 'VARCHAR', 'what a contract is for'),
  ('usage', 'VARCHAR', 'how a contract is meant to be used'), ('limitations', 'VARCHAR', 'what a contract does not cover'),
  ('sla', 'OBJECT', 'how fresh a contract is kept'), ('source', 'OBJECT', 'where a source''s files are and what a delivery is: full, patch or append'),
  ('table', 'ARRAY', 'on a build view: the table it fills'), ('check', 'OBJECT', 'on a view: its rows break this rule; rule, severity and the dimension of quality it measures'),
  ('decision', 'VARCHAR', 'the decision of a person a fact rests on'),
  ('required', 'BOOLEAN|OBJECT', 'filter: a value is there; or {"when": {"column": c, "is": v}}'),
  ('allowed_values', 'ARRAY', 'filter: the values a column may take'),
  ('minimum', 'UBIGINT|BIGINT|DOUBLE|VARCHAR|OBJECT', 'filter: the smallest value; or {"column": c}'),
  ('maximum', 'UBIGINT|BIGINT|DOUBLE|VARCHAR|OBJECT', 'filter: the largest value; or {"column": c}'),
  ('pattern', 'VARCHAR', 'filter: a regular expression the text matches'),
  ('references', 'OBJECT', 'filter: a relationship, the value is a value of another table''s column: {"table": "<schema>.<table>", "column": c}');
-- A question shows a `form` (fields to settle) or a `proposal` (a table, column by column), or neither.
CREATE TABLE gloss.question (question_id VARCHAR, subjects VARCHAR[][], question VARCHAR, evidence VARCHAR, form JSON, proposal VARCHAR);
-- `value`: the fields a person settled, or what they changed in a proposed table.
CREATE TABLE gloss.decision (question_id VARCHAR, answer VARCHAR, note VARCHAR, value JSON);
-- What someone says on a question without deciding it: "I do not know", "not mine, ask …", a doubt, a hint. The question stays open.
CREATE TABLE gloss.remark (question_id VARCHAR, remark VARCHAR);
CREATE TABLE gloss.load (schema_name VARCHAR, note VARCHAR);                 -- "read this source's files again"
-- Written by the loop: what was computed, and the snapshot it read (built_snapshot_id).
CREATE TABLE gloss.result (kind VARCHAR, schema_name VARCHAR, part VARCHAR, object_name VARCHAR, column_name VARCHAR,
                           measure VARCHAR, value DOUBLE, error VARCHAR, built_snapshot_id BIGINT);
-- A run of one source or contract: everything stated for it was built and computed at the snapshot it read (built_snapshot_id).
CREATE TABLE gloss.run (schema_name VARCHAR, built_snapshot_id BIGINT);
