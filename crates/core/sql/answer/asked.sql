-- Generates the read of the questions this call asked whose subject names nothing: no table, view or column that is
-- there, and no term of one in a word of the vocabulary. An answer to such a question would decide nothing.
SELECT 'SELECT ' || gloss._lib.lit(schema_name || '._gloss.question') || ' AS "object", question_id || '': the subject '' || path::VARCHAR || '' matches no table, view or column, and no metadata property of one'' AS problem'
       || ' FROM gloss._lib.subjects(' || gloss._lib.lit(schema_name) || ') WHERE NOT found AND snapshot_id > ' || getvariable('since') || ' ORDER BY ALL' AS run
FROM _gloss_touched WHERE (part, object_name) = ('_gloss', 'question') AND rows_changed;
