-- What DuckLake has no place for. Insert only. Who, when and why of a row are its snapshot's.

-- The vocabulary: the names a stated fact may carry, each with the JSON types its value may have and what it
-- means. One for the lake, in `gloss`. A name of your own is a row here.
CREATE TABLE gloss.vocabulary (name VARCHAR, shape VARCHAR, description VARCHAR);  -- shape: the JSON types a value may have
INSERT INTO gloss.vocabulary VALUES
  ('description', 'VARCHAR', 'what it means'), ('unit', 'VARCHAR', 'the unit of a number'), ('grain', 'VARCHAR', 'what one row is'),
  ('key', 'ARRAY', 'the columns that identify a row'),
  ('role', 'VARCHAR', 'on a table: fact, dimension or bridge; on a column: key, measure, dimension, time or attribute'),
  ('fact_type', 'VARCHAR', 'on a fact: transaction, periodic snapshot or accumulating snapshot'),
  ('additivity', 'VARCHAR', 'on a measure: additive, semi-additive, ratio or non-additive'),
  ('validity', 'OBJECT', 'on a table that keeps history: the columns a row holds from and to, {"from": c, "to": c}'),
  ('hierarchy', 'ARRAY', 'on a dimension: its columns from the finest level to the coarsest'),
  ('codes', 'OBJECT', 'on a column of codes: what each code means, {"<code>": "<meaning>"}'),
  ('empty_means', 'VARCHAR', 'what an empty value says: unknown, not applicable, zero or not yet'),
  ('derivation', 'VARCHAR', 'how a value is made from what was delivered: a conversion, a mapping, a formula. No counts: a later delivery makes them wrong'),
  ('classification', 'VARCHAR', 'how sensitive a column is: public, internal, confidential or personal'), ('owner', 'VARCHAR', 'who decides'), ('purpose', 'VARCHAR', 'what a contract is for'),
  ('status', 'VARCHAR', 'on a contract: active once its owner accepted it. It counts where a person wrote it; without it a contract is a draft'),
  ('usage', 'VARCHAR', 'how a contract is meant to be used'), ('limitations', 'VARCHAR', 'what a contract does not cover, in words that hold after the next delivery: a count is a rule or a check'),
  ('sla', 'OBJECT', 'how fresh a contract is kept'), ('source', 'OBJECT', 'where a source''s files are and what a delivery is: full, patch or append'),
  ('table', 'ARRAY', 'on a build view: the table it fills'), ('check', 'OBJECT', 'on a view in _checks, whose rows break this rule: rule, severity and the dimension of quality it measures'),
  ('decision', 'VARCHAR', 'the decision of a person a fact rests on'),
  ('required', 'BOOLEAN|OBJECT', 'filter: a value is there; or {"when": {"column": c, "is": v}}'),
  ('allowed_values', 'ARRAY', 'filter: the values a column may take'),
  ('minimum', 'UBIGINT|BIGINT|DOUBLE|VARCHAR|OBJECT', 'filter: the smallest value; or {"column": c}'),
  ('maximum', 'UBIGINT|BIGINT|DOUBLE|VARCHAR|OBJECT', 'filter: the largest value; or {"column": c}'),
  ('pattern', 'VARCHAR', 'filter: a regular expression the text matches'),
  ('leave_out', 'ARRAY', 'which rules leave a row out of an output: on a column its filters by name, ["minimum"]; on a table ["key"] for a key that repeats. A rule not named marks its rows and passes them on'),
  ('references', 'OBJECT', 'filter: a relationship, the value is a value of another table''s column: {"table": "<schema>.<table>", "column": c}');

-- The metadata about one source or contract: these tables, in its part `<schema>._gloss`. The part is made with
-- the schema. Each is read as any table, `<schema>._gloss.<table>`, with `snapshot_id` and `rowid` beside its columns.
CREATE MACRO gloss._lib.metadata() AS TABLE FROM (VALUES
  -- written by people and agents
  ('schema_comment', MAP {'comment': 'JSON'}),            -- what is stated on the schema itself: DuckLake takes no comment on a schema
  ('load', MAP {'note': 'VARCHAR'}),                      -- "read this source's files again"
  -- a question shows a `form` (fields to settle) or a `proposal` (a table, column by column), or neither
  ('question', MAP {'question_id': 'VARCHAR', 'subjects': 'VARCHAR[][]', 'question': 'VARCHAR', 'evidence': 'VARCHAR', 'form': 'JSON', 'proposal': 'VARCHAR'}),
  -- `value`: the fields a person settled, or what they changed in a proposed table
  ('decision', MAP {'question_id': 'VARCHAR', 'answer': 'VARCHAR', 'note': 'VARCHAR', 'value': 'JSON'}),
  -- what someone says on a question without deciding it; the question stays open
  ('remark', MAP {'question_id': 'VARCHAR', 'remark': 'VARCHAR'}),
  -- written by the server: what it did that the lake does not show by itself, and the snapshot it read then
  ('result', MAP {'kind': 'VARCHAR', 'part': 'VARCHAR', 'object_name': 'VARCHAR', 'column_name': 'VARCHAR', 'measure': 'VARCHAR',
                  'value': 'DOUBLE', 'error': 'VARCHAR', 'built_snapshot_id': 'BIGINT'}),
  -- written by the server: the lines of a file a load left out, as the engine's reader gave them, where the build
  -- view reads with `store_rejects = true`. `part` and `object_name` are the build view's.
  ('rejected', MAP {'part': 'VARCHAR', 'object_name': 'VARCHAR', 'file': 'VARCHAR', 'line': 'BIGINT', 'column_name': 'VARCHAR',
                    'error_type': 'VARCHAR', 'csv_line': 'VARCHAR', 'error_message': 'VARCHAR', 'built_snapshot_id': 'BIGINT'})) m(table_name, columns);
