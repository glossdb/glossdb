-- Generates the calls that put the inlined rows of our tables into one file per table: the vocabulary, and the
-- metadata of each source and contract. Run after the loop, outside any transaction.
SELECT 'CALL ducklake_flush_inlined_data(''lake'', schema_name => ' || gloss.lit(schema_name) || ')' AS run
FROM (SELECT 'gloss' AS schema_name
      UNION ALL SELECT gloss.name(schema_name, '_gloss') FROM gloss.schema_path WHERE live AND part = '_gloss')
ORDER BY 1;
