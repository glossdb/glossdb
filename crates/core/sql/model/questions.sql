-- Generates the macro gloss_model.upstream_question(<schema>): the statement that returns the open questions on the
-- tables and views of other schemas that the views of a source or output read, directly or through other views, one
-- row for each thing a question names. gloss.contract runs that statement. A macro cannot read a table whose name it
-- learns from a row; this macro gives it the names. It is kept in memory, holds no data, and is written again
-- whenever the lake's definitions moved.
WITH RECURSIVE u(schema_name, thing) AS (
  SELECT h.schema_name, e.needs FROM gloss._lib.here h JOIN gloss_model.edge e ON e.thing = h.thing WHERE h.part = '' AND h.kind = 'view'
  UNION
  SELECT u.schema_name, e.needs FROM u JOIN gloss_model.edge e ON e.thing = u.thing),
r AS (SELECT u.schema_name, h.schema_name AS read_schema, list_sort(list(DISTINCT gloss._lib.lit(h.object_name))).list_aggr('string_agg', ', ') AS objects
      FROM u JOIN gloss._lib.tables h USING (thing)
      -- of the sources and outputs: a schema without `_gloss` holds no question
      WHERE h.part = '' AND h.schema_name <> u.schema_name AND h.schema_name IN (SELECT schema_name FROM gloss.schemas WHERE part = '_gloss') GROUP BY ALL),
t AS (SELECT schema_name,
             string_agg('SELECT q.schema_name, s.object_name, s.column_name, s.property, q.question_id, q.question, q.asked_by, q.snapshot_id FROM gloss.questions(' || gloss._lib.lit(read_schema)
                        || ') q JOIN gloss._lib.subjects(' || gloss._lib.lit(read_schema) || ') s USING (question_id) WHERE s.part = '''' AND s.object_name IN (' || objects
                        || ') AND coalesce(q.answer = ''unknown'', true)', ' UNION ALL ' ORDER BY read_schema) AS statement
      FROM r GROUP BY 1)
-- a schema whose views read no other schema, and any other name: a statement with these columns and no row
SELECT 'CREATE OR REPLACE MACRO gloss_model.upstream_question(of) AS '
       || coalesce('CASE of ' || (SELECT string_agg('WHEN ' || gloss._lib.lit(schema_name) || ' THEN ' || gloss._lib.lit(statement), ' ' ORDER BY schema_name) FROM t) || ' ELSE ' || e.none || ' END', e.none) AS run
FROM (SELECT gloss._lib.lit('SELECT NULL::VARCHAR AS schema_name, NULL::VARCHAR AS object_name, NULL::VARCHAR AS column_name, NULL::VARCHAR AS property, NULL::VARCHAR AS question_id, NULL::VARCHAR AS question, NULL::VARCHAR AS asked_by, NULL::BIGINT AS snapshot_id WHERE false') AS none) e;
