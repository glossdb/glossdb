-- Reads on a table, for measuring before assuming. Each takes a table by its name in quotes and a column by
-- its name, several in brackets. Nothing is stored.

-- The texts that stand for no value in a delivered file, for a load to pass to its reader. `NA` is not on it:
-- it is a code in real files, of a country among others.
CREATE MACRO gloss.empty_texts() AS ['', 'NULL', 'null', 'None', 'NaN', 'nan', 'N/A', 'n/a', '#N/A', '#NULL!', '#REF!', '#VALUE!',
  '#DIV/0!', '#NAME?', '#NUM!', '#ERR', '-', '--', '---', '?', '??'];

-- What a table's text columns hold. The values the engine's own casts and a few common date formats read are
-- counted; every other value is reduced to its shape, a digit to 9 and a run of letters to A, and the commonest
-- shapes come back with their count and an example, so a format nobody listed is shown. A shape is listed when
-- it covers a twentieth of those values: free text lists none and says how many shapes it has. Digits with a
-- leading zero are no number: as one they would lose the zero.
CREATE MACRO gloss.text_shape(t) AS TABLE
WITH k AS (SELECT *, row_number() OVER () AS position FROM (UNPIVOT (SELECT min(typeof(COLUMNS(*))) FROM query_table(t)) ON COLUMNS(*) INTO NAME column_name VALUE kind)),
u AS (UNPIVOT (SELECT COLUMNS(*)::VARCHAR FROM query_table(t)) ON COLUMNS(*) INTO NAME column_name VALUE v),
d AS (SELECT column_name, k.position, v, count(*) AS n FROM u JOIN k USING (column_name) WHERE k.kind = 'VARCHAR' GROUP BY ALL),
r AS (SELECT column_name, position, v, n,
  list_contains(gloss.empty_texts(), v) OR trim(v) IN ('', 'NA') AS empty_text,
  TRY_CAST(v AS DOUBLE) IS NOT NULL AND NOT regexp_matches(v, '^-?0[0-9]') AS number,
  regexp_full_match(v, '-?[0-9][0-9., ]*,[0-9., ]*') AS number_with_comma,
  TRY_CAST(v AS TIMESTAMPTZ) IS NOT NULL AS date_iso,
  length(v) = 8 AND try_strptime(v, '%Y%m%d') IS NOT NULL AS date_compact,
  try_strptime(v, ['%d/%m/%Y', '%d.%m.%Y', '%d-%m-%Y']) AS day_first, try_strptime(v, ['%m/%d/%Y', '%m.%d.%Y', '%m-%d-%Y']) AS month_first,
  try_strptime(v, ['%d-%b-%y', '%d-%b-%Y', '%d %b %Y', '%d %B %Y', '%b %d, %Y', '%B %d, %Y']) IS NOT NULL AS month_named FROM d),
o AS (SELECT *, NOT (empty_text OR number OR number_with_comma OR date_iso OR date_compact OR month_named
  OR day_first IS NOT NULL OR month_first IS NOT NULL) AS other,
  regexp_replace(regexp_replace(v, '[0-9]', '9', 'g'), '\p{L}+', 'A', 'g')[:40] AS shape FROM r),
s AS (SELECT column_name, shape, sum(n)::BIGINT AS n, min(v) AS example FROM o WHERE other GROUP BY ALL)
SELECT o.column_name, sum(n)::BIGINT AS filled, arg_max(v, n) AS commonest_value,
  coalesce(sum(n) FILTER (empty_text), 0)::BIGINT AS empty_texts,
  coalesce(sum(n) FILTER (number), 0)::BIGINT AS numbers,
  coalesce(sum(n) FILTER (number_with_comma), 0)::BIGINT AS numbers_with_comma,
  coalesce(sum(n) FILTER (date_iso), 0)::BIGINT AS dates_iso,
  coalesce(sum(n) FILTER (date_compact), 0)::BIGINT AS dates_compact,
  coalesce(sum(n) FILTER (day_first IS NOT NULL), 0)::BIGINT AS dates_day_first,
  coalesce(sum(n) FILTER (month_first IS NOT NULL), 0)::BIGINT AS dates_month_first,
  coalesce(sum(n) FILTER (month_named), 0)::BIGINT AS dates_month_named,
  coalesce(sum(n) FILTER (day_first <> month_first), 0)::BIGINT AS dates_two_readings,
  coalesce(sum(n) FILTER (other), 0)::BIGINT AS other,
  (SELECT count(*) FROM s WHERE s.column_name = o.column_name) AS other_shapes,
  (SELECT coalesce(list({'shape': shape, 'values': n, 'example': example} ORDER BY n DESC, shape)[:5], [])
   FROM s WHERE s.column_name = o.column_name
     AND s.n * 20 >= (SELECT sum(n) FROM s x WHERE x.column_name = o.column_name)) AS other_commonest
FROM o GROUP BY o.column_name, o.position ORDER BY o.position;

-- How far the values of two columns are the same set: whether one can refer to the other, or two sources
-- share their codes. Where few values are shared, the two columns do not relate.
CREATE MACRO gloss.value_overlap(a, ak, b, bk) AS TABLE
WITH l AS (SELECT ak AS v, count(*) AS n FROM query_table(a) WHERE ak IS NOT NULL GROUP BY ALL),
     r AS (SELECT DISTINCT bk AS v FROM query_table(b) WHERE bk IS NOT NULL)
SELECT (SELECT count(*) FROM l) AS a_values, (SELECT count(*) FROM r) AS b_values,
       (SELECT count(*) FROM l WHERE v IN (FROM r)) AS shared_values,
       (SELECT coalesce(sum(n), 0)::BIGINT FROM l WHERE v NOT IN (FROM r)) AS a_rows_outside,
       (SELECT list(v::VARCHAR ORDER BY n DESC)[:5] FROM l WHERE v NOT IN (FROM r)) AS a_only,
       (SELECT list(v::VARCHAR ORDER BY v)[:5] FROM r WHERE v NOT IN (SELECT v FROM l)) AS b_only;

-- The keys that repeat: `k` is a column, or several in brackets.
CREATE MACRO gloss.key_repeats(t, k) AS TABLE
SELECT k AS key, count(*) AS rows FROM query_table(t) WHERE k IS NOT NULL GROUP BY ALL HAVING count(*) > 1;

-- The keys of one table that another does not hold, and in how many rows each occurs.
CREATE MACRO gloss.orphans(c, ck, p, pk) AS TABLE
SELECT ck AS key, count(*) AS rows FROM query_table(c)
WHERE ck IS NOT NULL AND ck NOT IN (SELECT pk FROM query_table(p) WHERE pk IS NOT NULL) GROUP BY ALL;

-- The columns that tell the rows of a table apart: filled in every row, no value twice.
CREATE MACRO gloss.key_candidate(t) AS TABLE
WITH n AS (SELECT count(*) AS row_count FROM query_table(t)),
d AS (UNPIVOT (SELECT count(DISTINCT COLUMNS(*)) FROM query_table(t)) ON COLUMNS(*) INTO NAME column_name VALUE distinct_values),
f AS (UNPIVOT (SELECT count(COLUMNS(*)) FROM query_table(t)) ON COLUMNS(*) INTO NAME column_name VALUE filled)
SELECT d.column_name, n.row_count FROM d JOIN f USING (column_name), n
WHERE n.row_count > 1 AND d.distinct_values = n.row_count AND f.filled = n.row_count;
