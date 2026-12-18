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

-- What there is to read, one row per read. `call`: how it is called; `gives`: its columns.
-- The lineage of columns is for the screen and is not listed.
CREATE TABLE gloss.reads (call VARCHAR, answers VARCHAR, gives VARCHAR);
INSERT INTO gloss.reads VALUES
  ('gloss.vocabulary', 'what a fact may say: each property with the JSON types of its value', 'name, shape, description'),
  ('gloss.schemas', 'every schema by its parts; a source or an output has part ''''', 'schema_id, schema_name, part'),
  ('gloss.objects', 'every table, view and macro. DuckDB''s own catalogs show a part (_build, _checks) without its schema', 'object_id, kind, schema_name, part, object_name, snapshot_id'),
  ('gloss.columns', 'their columns with types', 'schema_name, part, object_name, column_name, column_order, column_type, kind'),
  ('gloss.facts(''<schema>'')', 'everything stated on a source or output. decided: a person said it; measured: the lake watches it; neither: assumed. problem: not understood. The text of a value is value->>''$''', 'schema_name, part, object_name, column_name, property, value, snapshot_id, author, reason, decision, decided, measured, problem'),
  ('gloss.contract(''<schema>'')', 'how the contract of a source or output stands: accepted or draft, and what changed since', 'schema_name, status, accepted_by, accepted_snapshot, changed_since, terms_decided, terms_measured, terms_assumed, checks, questions_open'),
  ('gloss.checks(''<schema>'')', 'every check with its rule; sql counts the rows it finds', 'schema_name, part, object_name, rule, severity, dimension, sql'),
  ('gloss.open_questions(''<schema>'')', 'the questions nobody decided yet, with their remarks', 'schema_name, question_id, subjects, question, evidence, form, proposal, asked_by, snapshot_id, remarks'),
  ('gloss.unspecified(''<schema>'')', 'what nobody stated yet of grain, key and role, and of the columns a view names', 'schema_name, object_name, column_name, property'),
  ('gloss.broken_views(''<schema>'')', 'the views that name a column that was dropped or renamed, and who did it', 'schema_name, part, object_name, in_schema, in_part, in_object, column_name, renamed_to, snapshot_id, author, reason'),
  ('gloss.results(''<schema>'')', 'the newest outcome of each load, with the error of one that stopped', 'schema_name, kind, part, object_name, column_name, measure, value, error, built_snapshot_id'),
  ('gloss.rejected(''<source>'')', 'the lines the newest load left out, with the reason', 'schema_name, part, object_name, file, line, column_name, error_type, csv_line, error_message, built_snapshot_id'),
  ('gloss.load_change(''<schema>.<table>'', <from snapshot>, <to snapshot>)', 'what came between two snapshots against what stood, column by column, the biggest difference first. It marks nothing as wrong, and does not show rows that should have come and did not', 'column_name, line, value, before, in_what_came, difference'),
  ('gloss.slices(''<schema>.<table>'', per := <period>, measure := <measure>)', 'a table or view by each column with few values: rows per value, by period and with the measure''s sum. per and measure are columns or expressions, without quotes, and may be left out', 'column_name, member, period, rows, total'),
  ('gloss.key_candidate(''<schema>.<table>'')', 'the columns filled in every row with no value twice', 'column_name, row_count'),
  ('gloss.key_repeats(''<schema>.<table>'', <column>)', 'the values several rows share; several columns as (<column>, <column>)', 'key, rows'),
  ('gloss.value_overlap(''<schema>.<table>'', <column>, ''<schema>.<table>'', <column>)', 'how far two columns hold the same values, and how many rows one value has on each side', 'a_values, b_values, shared_values, a_most_rows_per_value, b_most_rows_per_value, a_rows_outside, a_only, b_only'),
  ('gloss.orphans(''<schema>.<table>'', <column>, ''<schema>.<table>'', <column>)', 'the values of the first column the second does not hold', 'key, rows'),
  ('gloss.text_shape(''<schema>.<table>'')', 'per text column how many values read as empty, as a number, as a date, and the commonest shapes of the rest', 'column_name, filled, commonest_value, empty_texts, numbers, numbers_with_comma, dates_iso, dates_compact, dates_day_first, dates_month_first, dates_month_named, dates_two_readings, other, other_shapes, other_commonest'),
  ('gloss.downstream(''<schema>'', ''<table, view or macro>'')', 'everything that depends on it', 'schema_name, part, object_name, kind, distance'),
  ('lake.snapshots()', 'every change: who, when and why', 'snapshot_id, snapshot_time, schema_version, changes, author, commit_message, commit_extra_info');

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
