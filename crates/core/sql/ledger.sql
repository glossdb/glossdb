-- What DuckLake has no place for. Insert only. Who, when and why of a row are its snapshot's.

-- The vocabulary: the names a stated fact may carry, each with the JSON types its value may have and what it
-- means. One for the lake, in `gloss`. A name of your own is a row here.
CREATE TABLE gloss.vocabulary (name VARCHAR, shape VARCHAR, description VARCHAR);  -- shape: the JSON types a value may have
INSERT INTO gloss.vocabulary VALUES
  ('description', 'VARCHAR', 'the meaning of the object'), ('unit', 'VARCHAR', 'the unit of a numeric column'), ('grain', 'VARCHAR', 'what one row represents'),
  ('key', 'ARRAY', 'the columns that identify a row (the primary key)'),
  ('role', 'VARCHAR', 'on a table: fact, dimension or bridge; on a column: key, measure, dimension, time or attribute'),
  ('fact_type', 'VARCHAR', 'on a fact table: transaction, periodic snapshot or accumulating snapshot'),
  ('additivity', 'VARCHAR', 'on a measure: additive, semi-additive, ratio or non-additive'),
  ('validity', 'OBJECT', 'on a table with history: the columns with the start and the end of a row''s validity, {"from": c, "to": c}'),
  ('hierarchy', 'ARRAY', 'on a dimension: its columns from the finest level to the coarsest'),
  ('codes', 'OBJECT', 'on a code column: the meaning of each code, {"<code>": "<meaning>"}'),
  ('empty_means', 'VARCHAR', 'the meaning of an empty value: unknown, not applicable, zero or not yet'),
  ('derivation', 'VARCHAR', 'how a value is derived from the delivered data: a conversion, a mapping, a formula. Do not state row counts: the next delivery invalidates them'),
  ('classification', 'VARCHAR', 'the sensitivity of a column: public, internal, confidential or personal'), ('owner', 'VARCHAR', 'the person who decides about the schema'),
  ('specification', 'VARCHAR', 'on an output: the request as the consumer gave it: the text, or the file that contains it'),
  ('status', 'VARCHAR', 'on a contract: active after its owner accepted it. Only a value written by a person counts; without it the contract is a draft'),
  ('usage', 'VARCHAR', 'the intended use of the data'), ('limitations', 'VARCHAR', 'what the contract does not cover. Write it so that it stays true after the next delivery: express a count as a rule or a check'),
  ('sla', 'OBJECT', 'the agreed freshness of the data'), ('source', 'OBJECT', 'the location of a source''s files and the delivery mode: full, patch or append'),
  ('table', 'ARRAY', 'on a build view: the table it loads'), ('check', 'OBJECT', 'on a view in _checks: the rule its rows violate, severity, dimension and scope (table by default, delivery for checks on incoming files)'),
  ('required', 'BOOLEAN|OBJECT', 'rule: the value is not empty; or {"when": {"column": c, "is": v}}'),
  ('allowed_values', 'ARRAY', 'rule: the permitted values of a column'),
  ('minimum', 'UBIGINT|BIGINT|DOUBLE|VARCHAR|OBJECT', 'rule: the smallest permitted value; or {"column": c}'),
  ('maximum', 'UBIGINT|BIGINT|DOUBLE|VARCHAR|OBJECT', 'rule: the largest permitted value; or {"column": c}'),
  ('pattern', 'VARCHAR', 'rule: a regular expression the text must match'),
  ('leave_out', 'ARRAY', 'the rules whose violating rows an output excludes: on a column the names of its rules, ["minimum"]; on a table ["key"] for a repeated key. Rows that violate a rule not listed here are flagged and kept'),
  ('references', 'OBJECT', 'rule: a foreign key; the value must exist in a column of another table: {"table": ["<schema>", "<table>"], "column": c}');

-- The views and macros an agent reads, one row each. `call`: how to call it; `purpose`: its purpose; `returns`: its columns.
-- The lineage of columns is for the screen and is not listed.
CREATE TABLE gloss.reads (call VARCHAR, purpose VARCHAR, returns VARCHAR);
INSERT INTO gloss.reads VALUES
  ('gloss.vocabulary', 'the metadata properties, each with the JSON types of its value', 'name, shape, description'),
  ('gloss.schemas', 'every schema with its parts. A source or an output has part ''''', 'schema_id, schema_name, part'),
  ('gloss.objects', 'every table, view and macro. DuckDB''s own catalogs show a part (_build, _checks) without its schema', 'object_id, kind, schema_name, part, object_name, snapshot_id'),
  ('gloss.columns', 'the columns of every table and view, with their types', 'schema_name, part, object_name, column_name, column_order, column_type, kind'),
  ('gloss.contract(''<schema>'')', 'the data contract of a source or output: one row for the schema, one per table and view, and one per column on which a term is recorded or about which a question is asked; columns_not_stated on the row of a table or view lists its other columns with their types. terms: a JSON object with each metadata property as {"value", "basis"}; basis is decided (by a person), measured (a rule or a check validates it) or assumed (by an agent); the value null: not stated yet; on the row of the schema, upstream lists the schemas that its tables and views read; each has its own contract. questions: a reference to each question about the row (question_id, the property it names, the view it shows as proposal, asked_by, answered_by once answered); gloss.questions has its text and answer. result: on a table of a source its latest load, on a check its result at the current snapshot (table) or last successful load (delivery), or pending. snapshot_id: the snapshot that recorded the terms; lake.snapshots() has its author and reason. One row per term: FROM gloss.contract(''<schema>'') c, json_each(c.terms) t', 'schema_name, part, object_name, column_name, type, terms, columns_not_stated, questions, result, snapshot_id, changed_since'),
  ('gloss.checks(''<schema>'')', 'table checks run at the current snapshot. Delivery checks report the last successful load, or pending until the next load. sql runs the view against live inputs', 'schema_name, part, object_name, rule, severity, dimension, scope, pending, rows_found, error, snapshot_id, sql'),
  ('gloss.questions(''<schema>'')', 'the questions of a source or output in the order they were asked, with the remarks and the owner''s answer. A question without an answer is open', 'schema_name, question_id, subjects, question, evidence, form, proposal, asked_by, snapshot_id, remarks, answer, note, value, answered_by, answered_snapshot'),
  ('gloss.broken_views(''<schema>'')', 'the views that reference a dropped or renamed column, and who changed the column', 'schema_name, part, object_name, in_schema, in_part, in_object, column_name, renamed_to, snapshot_id, author, reason'),
  ('gloss.results(''<schema>'')', 'the latest result of each load, with the error of a failed load', 'schema_name, kind, part, object_name, column_name, measure, value, error, built_snapshot_id, snapshot_id'),
  ('gloss.rejected(''<source>'')', 'the lines the latest load skipped, with the reason', 'schema_name, part, object_name, file, line, column_name, error_type, csv_line, error_message, built_snapshot_id'),
  ('gloss.load_change(''<schema>'', ''<table>'', <from snapshot>, <to snapshot>)', 'the rows a load brought, compared column by column with the table before the load, largest difference first. The result of a load and the row of the table in gloss.contract give the statement with its two snapshots (`query`). It does not judge a change, and it does not show rows that are missing from the delivery', 'column_name, line, value, before, in_delivery, difference'),
  ('gloss.slices(''<schema>.<table>'', per := <period>, measure := <measure>)', 'a table or view grouped by each low-cardinality column: rows per value and per period, with the sum of the measure. per and measure are columns or expressions without quotes; both are optional', 'column_name, member, period, rows, total'),
  ('gloss.key_candidate(''<schema>.<table>'')', 'the columns that are filled in every row and have no repeated value', 'column_name, row_count'),
  ('gloss.key_repeats(''<schema>.<table>'', <column>)', 'the values that several rows share; several columns as (<column>, <column>)', 'key, rows'),
  ('gloss.value_overlap(''<schema>.<table>'', <column>, ''<schema>.<table>'', <column>)', 'how many values two columns share, and the largest number of rows per value on each side', 'a_values, b_values, shared_values, a_most_rows_per_value, b_most_rows_per_value, a_rows_outside, a_only, b_only'),
  ('gloss.orphans(''<schema>.<table>'', <column>, ''<schema>.<table>'', <column>)', 'the values of the first column that are missing in the second', 'key, rows'),
  ('gloss.text_shape(''<schema>.<table>'')', 'per text column: how many values are empty, numbers or dates, and the most common formats of the rest', 'column_name, filled, most_common_value, empty_texts, numbers, numbers_with_comma, dates_iso, dates_compact, dates_day_first, dates_month_first, dates_month_named, dates_ambiguous, other, other_shapes, other_most_common'),
  ('gloss.downstream(''<schema>'', ''<table, view or macro>'')', 'every object that depends on it', 'schema_name, part, object_name, kind, distance'),
  ('gloss.upstream(''<schema>'', ''<view or macro>'')', 'every object it depends on, down to the build views of the sources', 'schema_name, part, object_name, kind, distance'),
  ('lake.snapshots()', 'every snapshot: author, time and reason', 'snapshot_id, snapshot_time, schema_version, changes, author, commit_message, commit_extra_info');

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
