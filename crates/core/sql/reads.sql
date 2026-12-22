-- Reads on a table, for measuring before assuming. Each takes a table by its name in quotes and a column by
-- its name, several in brackets. Nothing is stored.

-- The texts that stand for no value in a delivered file, for a load to pass to its reader. `NA` is not on it:
-- it is a code in real files, of a country among others.
CREATE MACRO gloss.empty_texts() AS ['', 'NULL', 'null', 'None', 'NaN', 'nan', 'N/A', 'n/a', '#N/A', '#NULL!', '#REF!', '#VALUE!',
  '#DIV/0!', '#NAME?', '#NUM!', '#ERR', '-', '--', '---', '?', '??', '.', 'MISSING', 'UNKNOWN', 'UNDEFINED', 'NOT SET'];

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
SELECT o.column_name, sum(n)::BIGINT AS filled, arg_max(v, n) AS most_common_value,
  coalesce(sum(n) FILTER (empty_text), 0)::BIGINT AS empty_texts,
  coalesce(sum(n) FILTER (number), 0)::BIGINT AS numbers,
  coalesce(sum(n) FILTER (number_with_comma), 0)::BIGINT AS numbers_with_comma,
  coalesce(sum(n) FILTER (date_iso), 0)::BIGINT AS dates_iso,
  coalesce(sum(n) FILTER (date_compact), 0)::BIGINT AS dates_compact,
  coalesce(sum(n) FILTER (day_first IS NOT NULL), 0)::BIGINT AS dates_day_first,
  coalesce(sum(n) FILTER (month_first IS NOT NULL), 0)::BIGINT AS dates_month_first,
  coalesce(sum(n) FILTER (month_named), 0)::BIGINT AS dates_month_named,
  coalesce(sum(n) FILTER (day_first <> month_first), 0)::BIGINT AS dates_ambiguous,
  coalesce(sum(n) FILTER (other), 0)::BIGINT AS other,
  (SELECT count(*) FROM s WHERE s.column_name = o.column_name) AS other_shapes,
  (SELECT coalesce(list({'shape': shape, 'values': n, 'example': example} ORDER BY n DESC, shape)[:5], [])
   FROM s WHERE s.column_name = o.column_name
     AND s.n * 20 >= (SELECT sum(n) FROM s x WHERE x.column_name = o.column_name)) AS other_most_common
FROM o GROUP BY o.column_name, o.position ORDER BY o.position;

-- A table or view by its categories, and over time: for each column with few values (`most` or fewer, counted
-- approximately in one pass before anything is grouped), each value with its rows; with `per`, a column or an
-- expression of the row such as year(<date>), per period; with `measure`, the sum of that column or expression
-- beside the rows. An empty value is a member too, and is not counted among the values. A member's periods
-- stand side by side. `period` and `total` are NULL where none was asked for.
CREATE MACRO gloss.slices(t, per := NULL, measure := NULL, most := 30) AS TABLE
WITH k AS (UNPIVOT (SELECT approx_count_distinct(COLUMNS(*)) FROM query_table(t)) ON COLUMNS(*) INTO NAME column_name VALUE members),
u AS (FROM (SELECT per AS _gloss_period, measure AS _gloss_measure, COLUMNS(*)::VARCHAR FROM query_table(t))
      UNPIVOT INCLUDE NULLS (member FOR column_name IN (COLUMNS(* EXCLUDE (_gloss_period, _gloss_measure)))))
SELECT u.column_name, u.member, u._gloss_period AS period, count(*) AS rows, sum(u._gloss_measure) AS total
FROM u JOIN k ON k.column_name = u.column_name AND k.members <= most
GROUP BY ALL ORDER BY u.column_name, u.member, period;

-- How far the values of two columns are the same set: whether one can refer to the other, or two sources
-- share their codes. Where few values are shared, the two columns do not relate. The most rows one value
-- has on each side says whether the two relate one to one, one to many or many to many.
CREATE MACRO gloss.value_overlap(a, ak, b, bk) AS TABLE
WITH l AS (SELECT ak AS v, count(*) AS n FROM query_table(a) WHERE ak IS NOT NULL GROUP BY ALL),
     r AS (SELECT bk AS v, count(*) AS n FROM query_table(b) WHERE bk IS NOT NULL GROUP BY ALL)
SELECT (SELECT count(*) FROM l) AS a_values, (SELECT count(*) FROM r) AS b_values,
       (SELECT count(*) FROM l WHERE v IN (SELECT v FROM r)) AS shared_values,
       (SELECT max(n) FROM l) AS a_most_rows_per_value, (SELECT max(n) FROM r) AS b_most_rows_per_value,
       (SELECT coalesce(sum(n), 0)::BIGINT FROM l WHERE v NOT IN (SELECT v FROM r)) AS a_rows_outside,
       (SELECT list(v::VARCHAR ORDER BY n DESC)[:5] FROM l WHERE v NOT IN (SELECT v FROM r)) AS a_only,
       (SELECT list(v::VARCHAR ORDER BY v)[:5] FROM r WHERE v NOT IN (SELECT v FROM l)) AS b_only;

-- The keys that repeat: `k` is a column, or several in brackets.
CREATE MACRO gloss.key_repeats(t, k) AS TABLE
SELECT k AS key, count(*) AS rows FROM query_table(t) GROUP BY ALL HAVING count(*) > 1 ORDER BY 2 DESC, 1;

-- The keys of one table that another does not hold, and in how many rows each occurs.
CREATE MACRO gloss.orphans(c, ck, p, pk) AS TABLE
SELECT ck AS key, count(*) AS rows FROM query_table(c)
WHERE ck IS NOT NULL AND ck NOT IN (SELECT pk FROM query_table(p) WHERE pk IS NOT NULL) GROUP BY ALL ORDER BY 2 DESC, 1;

-- The columns that tell the rows of a table apart: filled in every row, no value twice.
CREATE MACRO gloss.key_candidate(t) AS TABLE
WITH n AS (SELECT count(*) AS row_count FROM query_table(t)),
d AS (UNPIVOT (SELECT count(DISTINCT COLUMNS(*)) FROM query_table(t)) ON COLUMNS(*) INTO NAME column_name VALUE distinct_values),
f AS (UNPIVOT (SELECT count(COLUMNS(*)) FROM query_table(t)) ON COLUMNS(*) INTO NAME column_name VALUE filled)
SELECT d.column_name, n.row_count FROM d JOIN f USING (column_name), n
WHERE n.row_count > 1 AND d.distinct_values = n.row_count AND f.filled = n.row_count ORDER BY d.column_name;

-- What a load brought to a table, compared with the table before the load. `from_snapshot`, `to_snapshot`: the
-- snapshots of the load, as the result of the load and the contract name them. The delivery is the rows that the
-- range inserted or updated (DuckLake's change feed); the previous state is the table as of `to_snapshot` without
-- these rows and with the rows that the range deleted or updated, as they were. Both are fixed by the two
-- snapshots: a later load does not change the answer. A column that was added after `to_snapshot` is not compared.
-- Per column: how often it is empty; the share of each value where it has at most 30; the typical value (the
-- median) and the range of a number; the range of a date. A stated fact decides which lines a column gets: with a
-- `unit` it is an amount (typical value and range), with `allowed_values` or `references`, or as a part of the
-- stated key, a code (shares); without one the engine's type decides. No threshold: within each kind of line the
-- biggest difference comes first, and the reader judges.
CREATE MACRO gloss.load_change(of, of_table, from_snapshot, to_snapshot) AS TABLE
WITH feed AS MATERIALIZED (FROM ducklake_table_changes('lake', of, of_table, from_snapshot, to_snapshot)),
came AS (SELECT * EXCLUDE (snapshot_id, rowid, change_type) FROM feed WHERE change_type IN ('insert', 'update_postimage')),
-- the table before the range: as of its end, without the rows the range brought and with the rows it took. Not
-- `AT (VERSION => from_snapshot - 1)`: the first load creates the table, and the table has no earlier version
stood AS (SELECT * EXCLUDE (_gloss_rowid)
          FROM query('SELECT rowid AS _gloss_rowid, * FROM lake.' || gloss._lib.sql_name(of, '', of_table) || ' AT (VERSION => ' || to_snapshot::BIGINT || ')')
          WHERE _gloss_rowid NOT IN (SELECT rowid FROM feed WHERE change_type IN ('insert', 'update_postimage'))
          UNION ALL BY NAME
          SELECT * EXCLUDE (snapshot_id, rowid, change_type) FROM feed WHERE change_type IN ('delete', 'update_preimage')),
ty AS (SELECT c.column_name AS col,
              coalesce(bool_or(f.property = 'unit'), false) AS amount, -- a code, or a part of the stated key: its size says nothing
              coalesce(bool_or(f.property IN ('allowed_values', 'references')), false)
                OR EXISTS (FROM gloss._lib.keys(of) k WHERE k.object_name = of_table AND list_contains(k.key, c.column_name)) AS code,
              any_value(c.column_type) IN ('date') OR any_value(c.column_type) LIKE 'timestamp%' AS date,
              any_value(c.column_type) NOT IN ('varchar', 'boolean', 'date', 'blob', 'uuid') AND any_value(c.column_type) NOT LIKE 'timestamp%' AS number
       FROM gloss.columns c LEFT JOIN gloss._lib.facts(of) f
         ON (f.part, f.object_name, f.column_name) = (c.part, c.object_name, c.column_name) AND f.property IN ('unit', 'allowed_values', 'references')
       WHERE c.part = '' AND c.schema_name = of AND c.object_name = of_table GROUP BY 1),
u AS (SELECT 'came' AS side, col, v FROM (SELECT COLUMNS(*)::VARCHAR FROM came) UNPIVOT INCLUDE NULLS (v FOR col IN (COLUMNS(*)))
      UNION ALL SELECT 'stood', col, v FROM (SELECT COLUMNS(*)::VARCHAR FROM stood) UNPIVOT INCLUDE NULLS (v FOR col IN (COLUMNS(*)))),
n AS (SELECT side, col, count(*) AS n, count(*) FILTER (v IS NULL) / count(*) AS empty, count(DISTINCT v) AS vals,
             median(TRY_CAST(v AS DOUBLE)) AS typical, min(TRY_CAST(v AS DOUBLE)) AS lowest, max(TRY_CAST(v AS DOUBLE)) AS highest, min(v) AS first, max(v) AS last
      FROM u GROUP BY ALL),
few AS (SELECT col FROM n JOIN ty USING (col) WHERE NOT ty.amount AND NOT ty.date GROUP BY 1 HAVING max(vals) <= 30 AND bool_or(side = 'came')),
sh AS (SELECT side, col, v, count(*) / any_value(n.n) AS share FROM u JOIN n USING (side, col) SEMI JOIN few USING (col) WHERE v IS NOT NULL GROUP BY ALL),
ab AS (SELECT col, a.empty AS a_empty, b.empty AS b_empty, a.typical AS a_typical, b.typical AS b_typical, a.lowest AS a_lowest, b.lowest AS b_lowest,
              a.highest AS a_highest, b.highest AS b_highest, a.first AS a_first, b.first AS b_first, a.last AS a_last, b.last AS b_last,
              ty.date, (ty.amount OR ty.number) AND NOT ty.code AS sized
       FROM (FROM n WHERE side = 'came') a JOIN (FROM n WHERE side = 'stood') b USING (col) JOIN ty USING (col)),
lines AS (
  SELECT 1 AS o, col, 'empty' AS line, NULL AS value, round(b_empty, 3)::VARCHAR AS before, round(a_empty, 3)::VARCHAR AS in_delivery, abs(a_empty - b_empty) AS difference FROM ab
  UNION ALL
  SELECT 2, col, 'share of a value', v, round(coalesce(b.share, 0), 3)::VARCHAR, round(coalesce(a.share, 0), 3)::VARCHAR, abs(coalesce(a.share, 0) - coalesce(b.share, 0))
  FROM (FROM sh WHERE side = 'came') a FULL JOIN (FROM sh WHERE side = 'stood') b USING (col, v)
  UNION ALL
  SELECT 3, col, 'typical value', NULL, b_typical::VARCHAR, a_typical::VARCHAR, abs(a_typical - b_typical) / nullif(greatest(abs(a_typical), abs(b_typical)), 0) FROM ab WHERE sized
  UNION ALL
  SELECT 4, col, 'range', NULL, b_lowest::VARCHAR || ' to ' || b_highest::VARCHAR, a_lowest::VARCHAR || ' to ' || a_highest::VARCHAR,
         least(greatest(b_lowest - a_lowest, a_highest - b_highest, 0) / nullif(b_highest - b_lowest, 0), 1) FROM ab WHERE sized
  UNION ALL
  SELECT 4, col, 'range', NULL, b_first || ' to ' || b_last, a_first || ' to ' || a_last, (a_first < b_first OR a_last > b_last)::INTEGER FROM ab WHERE date)
SELECT col AS column_name, line, value, before, in_delivery, round(difference, 3) AS difference
FROM lines ORDER BY o, difference DESC NULLS LAST, col, value;
