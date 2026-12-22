-- Reads over DuckLake's own record, the server's model and our metadata. Nothing here is stored. Each takes the
-- source or contract it is about, and reads only the layers before it in this file.

-- 1. Questions and facts.
-- The questions of a source or contract, open and answered, in the order they were asked: every column of the row,
-- who asked, what was said on it since without deciding it (`remarks`), and the newest answer with who gave it.
-- Without an answer a question is open. `answer` 'unknown': the person did not know; that decides nothing.
CREATE MACRO gloss.questions(of) AS TABLE
SELECT q.schema_name, q.question_id, q.subjects, q.question, q.evidence, q.form, q.proposal, n.author AS asked_by, q.snapshot_id,
       (SELECT list({'by': m.author, 'remark': r.remark} ORDER BY r.snapshot_id, r.rowid)
        FROM gloss._lib.rows(of, 'remark') r JOIN __ducklake_metadata_lake.ducklake_snapshot_changes m ON m.snapshot_id = r.snapshot_id
        WHERE r.question_id = q.question_id) AS remarks,
       d.answer, d.note, d.value, d.author AS answered_by, d.snapshot_id AS answered_snapshot
FROM gloss._lib.rows(of, 'question') q JOIN __ducklake_metadata_lake.ducklake_snapshot_changes n ON n.snapshot_id = q.snapshot_id
LEFT JOIN (SELECT d.*, m.author
           FROM gloss._lib.rows(of, 'decision') d JOIN __ducklake_metadata_lake.ducklake_snapshot_changes m USING (snapshot_id)
           QUALIFY row_number() OVER (PARTITION BY d.question_id ORDER BY d.snapshot_id DESC, d.rowid DESC) = 1) d
  USING (question_id)
ORDER BY q.snapshot_id, q.rowid;

-- What each question is about, one row per subject. A subject names a table, a view or a column,
-- `[<schema>, <table or view>, <column>]`, with the part after the schema where it has one; or one term of it: the
-- property after the column, and '' for the column where the term is the table's or view's or, with '' for both, the
-- schema's. `found`: it names something that is there, and a property the vocabulary knows.
CREATE MACRO gloss._lib.subjects(of) AS TABLE
WITH place AS (
  SELECT part, object_name, column_name, list_filter([of, part, object_name, column_name], lambda x: x <> '') AS path,
         list_concat(list_filter([of, part], lambda x: x <> ''), [object_name, column_name]) AS term
  FROM (SELECT '' AS part, '' AS object_name, '' AS column_name
        UNION ALL SELECT part, object_name, '' FROM gloss._lib.tables WHERE schema_name = of AND part IN ('', '_build', '_checks')
        UNION ALL SELECT part, object_name, column_name FROM gloss.columns WHERE schema_name = of AND part IN ('', '_build', '_checks'))),
u AS (SELECT question_id, snapshot_id, unnest(subjects) AS path FROM gloss._lib.rows(of, 'question'))
SELECT u.question_id, u.snapshot_id, u.path, coalesce(p.part, t.part, '') AS part, coalesce(p.object_name, t.object_name, '') AS object_name,
       coalesce(p.column_name, t.column_name, '') AS column_name, CASE WHEN t.term IS NOT NULL THEN u.path[-1] END AS property,
       p.path IS NOT NULL OR (t.term IS NOT NULL AND u.path[-1] IN (SELECT name FROM gloss.vocabulary)) AS found
FROM u LEFT JOIN place p ON p.path = u.path LEFT JOIN place t ON p.path IS NULL AND t.term = list_slice(u.path, 1, len(u.path) - 1);

-- A table can inherit a key from its own schema's build view.
CREATE VIEW gloss._lib.key_target AS
SELECT schema_name, part, object_name, target[3] AS table_name FROM gloss_model.target
WHERE target[1] = schema_name AND target[2] = '';

-- What the contract (gloss.contract) and the server's plan are made of: every stated fact of a source or contract as it stands, on the schema itself (`<schema>._gloss.schema_comment`,
-- the newest row), on its tables and views and on their columns, one row per key, with who and why. A comment that
-- is not a JSON object is a description in plain words. A fact belongs to a name: a replaced view keeps what was
-- stated on the one before it. A fact on a column that is no longer there has ended; on a view the engine no longer
-- accepts no column is known, so its facts stand.
-- What a fact rests on is two things that do not exclude each other. `decided`: a person stated it, or a person
-- decided a question that names this very term among its `subjects`, `[<schema>, <table or view>, <column>, <property>]`
-- with '' for the column where the term is the table's or view's, and after the schema its part where it has one.
-- Such a question put a form or a plain question, not a table to look at: a decision on a `proposal` settles which
-- columns an output has and what they are called, and nothing that is stated on them. `question_id`: the newest
-- question that names the term, decided or open.
-- `measured`: the lake watches it at every change: a stated filter or a key, whose breaking rows the row view
-- marks (stated on the table or view, or on the build view that fills the table), or a check, whose rows are what it finds. Neither: an agent stated it and nothing watches it. `leave_out` names rules stated on the same table or column. `problem`: the vocabulary does not know the property (a misspelt name, or one
-- to declare with a row in gloss.vocabulary), or the value is not of a JSON type the vocabulary gives it.
CREATE MACRO gloss._lib.facts(of) AS TABLE
WITH n AS (SELECT object_id, any_value(part) AS part, arg_max(object_name, begin_snapshot) AS object_name
           FROM gloss._lib.named WHERE schema_name = of AND schema_id IN (SELECT schema_id FROM gloss.schemas) GROUP BY 1),
c AS (
  SELECT o.part, o.object_name, '' AS column_name, t.snapshot_id, t.comment
  FROM gloss._lib.object_comments t JOIN gloss._lib.tables o USING (thing) WHERE o.schema_name = of
  UNION ALL
  SELECT n.part, n.object_name, k.column_name, t.begin_snapshot, t.value
  FROM __ducklake_metadata_lake.ducklake_column_tag t JOIN n ON n.object_id = t.table_id
  JOIN (SELECT table_id, column_id, arg_max(column_name, begin_snapshot) AS column_name
        FROM __ducklake_metadata_lake.ducklake_column GROUP BY 1, 2) k USING (table_id, column_id)
  WHERE t.key = 'comment' AND gloss._lib.began(t.begin_snapshot)
  UNION ALL
  SELECT n.part, n.object_name, t.column_name, t.begin_snapshot, t.value
  FROM __ducklake_metadata_lake.ducklake_view_column_tag t JOIN n ON n.object_id = t.view_id
  WHERE t.key = 'comment' AND gloss._lib.began(t.begin_snapshot)),
has AS (SELECT part, object_name, column_name FROM gloss.columns WHERE schema_name = of),
said AS (
  SELECT c.part, c.object_name, c.column_name, c.snapshot_id, c.comment
  FROM (FROM c QUALIFY row_number() OVER (PARTITION BY part, object_name, column_name ORDER BY snapshot_id DESC) = 1) c
  WHERE EXISTS (FROM gloss._lib.tables o WHERE (o.schema_name, o.part, o.object_name) = (of, c.part, c.object_name))
    AND (c.column_name = '' OR (c.part, c.object_name, c.column_name) IN (FROM has) OR (c.part, c.object_name) NOT IN (SELECT part, object_name FROM has))
  UNION ALL
  SELECT '', '', '', snapshot_id, comment::VARCHAR FROM (FROM gloss._lib.rows(of, 'schema_comment') ORDER BY snapshot_id DESC, rowid DESC LIMIT 1)),
f AS (
  SELECT of AS schema_name, s.part, s.object_name, s.column_name, k.key AS property, k.value, s.snapshot_id, w.author, w.commit_message AS reason
  FROM said s JOIN __ducklake_metadata_lake.ducklake_snapshot_changes w USING (snapshot_id),
       json_each(CASE WHEN s.comment IS NULL THEN '{}' WHEN coalesce(TRY(json_type(s.comment)), '') = 'OBJECT' THEN s.comment ELSE json_object('description', s.comment) END) k),
-- each term a question names that asked about a term, not about a table to look at: the newest question on it
-- counts, so a term that is asked again is open again
about AS (
  SELECT u.path, arg_max(u.question_id, (u.snapshot_id, u.question_id)) AS question_id,
         arg_max(coalesce(u.answer <> 'unknown', false), (u.snapshot_id, u.question_id)) AS decided
  FROM (SELECT question_id, snapshot_id, answer, unnest(subjects) AS path FROM gloss.questions(of) WHERE proposal IS NULL) u
  GROUP BY 1)
SELECT f.*, g.question_id,
       f.author LIKE 'person:%' OR coalesce(g.decided, false) AS decided,
       (f.part = '' AND f.column_name <> '' AND (f.property IN ('required', 'allowed_values', 'minimum', 'maximum', 'pattern')
                                                 OR (f.property = 'references' AND gloss._lib.asked(f.value->'table') IS NOT NULL)))
         OR (f.column_name = '' AND f.object_name <> '' AND ((f.property = 'check' AND f.part = '_checks')
           OR (f.property = 'key' AND f.part IN ('', '_build') AND json_type(f.value) = 'ARRAY'))) AS measured,
       CASE WHEN p.name IS NULL THEN 'gloss.vocabulary does not define this property'
            WHEN NOT list_contains(string_split(p.shape, '|'), json_type(f.value)) THEN 'the value has the JSON type ' || json_type(f.value) || '; gloss.vocabulary defines ' || p.shape
            WHEN f.property = 'references' AND gloss._lib.asked(f.value->'table') IS NULL THEN '`table` is not a list ["<schema>", "<table>"]'
            WHEN f.property = 'leave_out' AND len(list_filter(TRY_CAST(f.value AS VARCHAR[]), lambda x: NOT list_contains(b.stated, x))) > 0
            THEN 'lists a rule that is not defined on this table or column' END AS problem
FROM f
LEFT JOIN about g ON g.path = list_concat(list_filter([of, f.part], lambda x: x <> ''), [f.object_name, f.column_name, f.property])
-- the rules stated on a name; a table's key is also the one stated on the view that fills it
LEFT JOIN (SELECT part, object_name, column_name, list(property) AS stated
           FROM (SELECT part, object_name, column_name, property FROM f
                 UNION SELECT '', t.table_name, '', 'key' FROM gloss._lib.key_target t JOIN f k USING (part, object_name)
                 WHERE k.column_name = '' AND k.property = 'key' AND t.schema_name = of) GROUP BY ALL) b
       ON f.property = 'leave_out' AND (b.part, b.object_name, b.column_name) = (f.part, f.object_name, f.column_name)
LEFT JOIN (SELECT name, arg_max(shape, snapshot_id) AS shape FROM gloss.vocabulary GROUP BY 1) p ON p.name = f.property
ORDER BY f.part, f.object_name, f.column_name, f.property;

-- A rule a stated fact brings: the rows of a column that break it. One macro per property that has one. `measured`
-- in gloss._lib.facts names these properties once; the row views and the result of a write read it.
-- `stated` is the comment's value; where it names another column of the row ({"column": ...}), `r` holds that column.
CREATE MACRO gloss._lib.bound(stated, r) AS CASE WHEN json_type(stated) = 'OBJECT' THEN to_json(r)->>(stated->>'column') ELSE stated->>'$' END;
-- Two values are compared as numbers where both are numbers (1 and 1.00 are the same, 2.5 is not 3), as given otherwise.
CREATE MACRO gloss._lib.number(x) AS TRY_CAST(x::VARCHAR AS DOUBLE);
CREATE MACRO gloss._lib.same(a, b) AS coalesce(gloss._lib.number(a) = gloss._lib.number(b), a::VARCHAR = b::VARCHAR);
CREATE MACRO gloss._lib.breaks_required(v, stated, r := NULL) AS v IS NULL AND CASE WHEN json_type(stated) = 'OBJECT'
  THEN gloss._lib.same(to_json(r)->>(stated->'when'->>'column'), stated->'when'->>'is') ELSE stated::BOOLEAN END;
CREATE MACRO gloss._lib.breaks_allowed_values(v, stated, r := NULL) AS v IS NOT NULL
  AND NOT list_bool_or(list_transform(stated::VARCHAR[], lambda x: gloss._lib.same(x, v)));
CREATE MACRO gloss._lib.breaks_minimum(v, stated, r := NULL) AS
  coalesce(gloss._lib.number(v) < gloss._lib.number(gloss._lib.bound(stated, r)), v < cast_to_type(gloss._lib.bound(stated, r), v));
CREATE MACRO gloss._lib.breaks_maximum(v, stated, r := NULL) AS
  coalesce(gloss._lib.number(v) > gloss._lib.number(gloss._lib.bound(stated, r)), v > cast_to_type(gloss._lib.bound(stated, r), v));
CREATE MACRO gloss._lib.breaks_pattern(v, stated, r := NULL) AS NOT regexp_matches(v::VARCHAR, stated->>'$');
-- A relationship reads another table, so the row view holds it as a query of its own and no macro. `references`
-- names the table as a build view's `table` does: `["<schema>", "<table>"]` (gloss._lib.asked).


-- 2. The graph, column by column. (Who depends on whom: gloss.upstream and gloss.downstream.)
-- The model's column edges, and those of the tables the server fills: such a column is the one of the same name of the
-- view that fills it. Where that view reads nothing of the lake the column ends at the table, as it was delivered.
CREATE VIEW gloss._lib.column_edge AS
WITH f AS (SELECT thing, needs FROM gloss_model.edge WHERE relationship = 'filled by'
           AND needs IN (SELECT thing FROM gloss_model.column_edge WHERE needs IS DISTINCT FROM thing))
FROM gloss_model.column_edge
UNION ALL
SELECT f.thing, t.column_name, 'value', f.needs, v.column_name
FROM f JOIN gloss_model.column v ON v.thing = f.needs
JOIN gloss._lib.here o ON o.thing = f.thing
JOIN __ducklake_metadata_lake.ducklake_column t ON t.table_id = o.object_id AND gloss._lib.as_of(t.begin_snapshot, t.end_snapshot) AND t.parent_column IS NULL AND lower(t.column_name) = lower(v.column_name)
UNION ALL
SELECT thing, '', 'rows', needs, '*' FROM f;

-- Where the columns of a view or of a table the server fills come from: for each the columns of tables its value is
-- made from, through everything between and across schemas (`basis` 'value'); and, with no column name, the columns of
-- tables that decide which rows it has, its own joins, filters and groups and those of what it reads (`basis` 'rows'),
-- and `*` for each table whose rows it reads.
-- `distance`: the views and tables on the shortest way, 1 for what the view reads itself or through a macro. A column ends at a table nothing of
-- the lake fills, or at a view that makes it from constants or reads it from a file (`in_column` NULL). `basis` 'not read': a view on the way (`in_schema`, `in_part`,
-- `in_object`) with a place that is not followed to a table, the place in `in_column`.
-- For a view in a part: gloss.column_lineage('<schema>', '<view>', of_part := '_checks').
CREATE MACRO gloss.column_lineage(of, of_view, of_part := '') AS TABLE
WITH RECURSIVE s AS MATERIALIZED (FROM gloss._lib.asked_for(of, of_part, of_view, of_kind := 'table')),
h AS MATERIALIZED (SELECT * FROM gloss._lib.column_edge WHERE thing IN (
  FROM s UNION ALL SELECT thing FROM gloss._lib.walk((SELECT list(thing) FROM s), false))),
w(column_name, basis, needs, in_column, distance) USING KEY (column_name, basis, needs, in_column) AS (
  SELECT DISTINCT column_name, basis, needs, in_column, 1 FROM h WHERE thing IN (FROM s) AND basis <> 'not read'
  UNION
  -- through a view: of a column what its value is made from, of its rows (`*`) what decides them
  SELECT n.* FROM (
    SELECT w.column_name, w.basis, h.needs, h.in_column, min(w.distance) + 1 AS distance
    FROM w JOIN h ON h.thing = w.needs AND CASE w.in_column WHEN '*' THEN h.basis = 'rows' ELSE h.basis = 'value' AND h.column_name = w.in_column END
    GROUP BY 1, 2, 3, 4) n
  LEFT JOIN recurring.w r ON (r.column_name, r.basis, r.needs) = (n.column_name, n.basis, n.needs) AND r.in_column IS NOT DISTINCT FROM n.in_column
  WHERE r.distance IS NULL)
SELECT w.column_name, w.basis, o.schema_name AS in_schema, o.part AS in_part, o.object_name AS in_object, w.in_column, w.distance
FROM w JOIN gloss._lib.here o ON o.thing = w.needs
WHERE w.in_column IS NULL OR (o.kind = 'table' AND NOT EXISTS (FROM h WHERE h.thing = w.needs AND h.column_name = CASE w.in_column WHEN '*' THEN '' ELSE w.in_column END))
UNION ALL
SELECT DISTINCT h.column_name, 'not read', o.schema_name, o.part, o.object_name, h.in_column, NULL FROM h JOIN gloss._lib.here o USING (thing) WHERE h.basis = 'not read'
ORDER BY column_name, basis, distance, in_schema, in_part, in_object, in_column;

-- What rests on a column of a table: the columns of views, and of the tables they fill, whose value is made from it,
-- through everything between and across schemas (`basis` 'value'); and, with no column name, those whose rows it decides (`basis` 'rows').
-- A column of a view is asked the same way, by the view and its column. `basis` 'not read', once per view: a view
-- above with a place that is not followed to a table; whether it depends is in its query.
CREATE MACRO gloss.column_impact(of, of_table, of_column, of_part := '') AS TABLE
WITH RECURSIVE s AS MATERIALIZED (FROM gloss._lib.asked_for(of, of_part, of_table, of_kind := 'table', of_column := of_column)),
h AS MATERIALIZED (SELECT * FROM gloss._lib.column_edge WHERE thing IN (
  SELECT thing FROM gloss._lib.walk((SELECT list(thing) FROM s), true))),
w(thing, column_name, basis, distance) USING KEY (thing, column_name, basis) AS (
  SELECT DISTINCT thing, column_name, basis, 1 FROM h WHERE needs IN (FROM s) AND in_column = of_column
  UNION
  -- what reads a dependent column, and where the rows depend, what reads the rows (`*`)
  SELECT n.* FROM (
    SELECT h.thing, h.column_name, h.basis, min(w.distance) + 1 AS distance
    FROM w JOIN h ON h.needs = w.thing AND h.in_column = CASE w.basis WHEN 'rows' THEN '*' ELSE w.column_name END
    GROUP BY 1, 2, 3) n
  LEFT JOIN recurring.w r ON (r.thing, r.column_name, r.basis) = (n.thing, n.column_name, n.basis) WHERE r.distance IS NULL)
SELECT o.schema_name, o.part, o.object_name, w.column_name, w.basis, w.distance FROM w JOIN gloss._lib.here o USING (thing)
UNION ALL
SELECT DISTINCT o.schema_name, o.part, o.object_name, '', 'not read', NULL FROM h JOIN gloss._lib.here o USING (thing) WHERE h.basis = 'not read'
ORDER BY distance, schema_name, part, object_name, column_name, basis;

-- The stated key of each table and output of a source or contract: the columns that say which thing a row is
-- about. An output states it on itself; a table on itself or on the view that fills it: where both do, one is chosen,
-- the same in every read. `stated`: the rows of gloss._lib.facts(of) as a list. A macro takes no table, and reading
-- the metadata of a schema is the expensive part, so a caller that has read it passes it on.
CREATE MACRO gloss._lib.keys_in(of, stated) AS TABLE
WITH f AS (SELECT s.part, s.object_name, s.property, s.value FROM (SELECT unnest(stated) AS s)
           WHERE s.column_name = '' AND s.object_name <> '' AND json_type(s.value) = 'ARRAY'),
k AS (
  SELECT object_name, TRY_CAST(value AS VARCHAR[]) AS key FROM f WHERE part = '' AND property = 'key'
  UNION ALL
  SELECT t.table_name, TRY_CAST(k.value AS VARCHAR[]) FROM gloss._lib.key_target t JOIN f k USING (part, object_name)
  WHERE k.property = 'key' AND t.schema_name = of)
SELECT object_name, arg_min(key, list_sort(key)::VARCHAR) AS key FROM k GROUP BY 1;
CREATE MACRO gloss._lib.keys(of) AS TABLE FROM gloss._lib.keys_in(of, (SELECT list(f) FROM gloss._lib.facts(of) f));

-- 3. State.
-- The latest outcome of what the server did for a source or output and the lake does not show by itself: a load, a
-- row view that DuckDB rejected. A row view that DuckDB accepted afterwards is not listed: the lake shows the view.
-- `built_snapshot_id`: the snapshot the work started from. `snapshot_id`: the snapshot that recorded the outcome;
-- for a load that is the snapshot of its rows. The outcome of a build view that was dropped, or of a row view whose
-- table was dropped, is not listed: nothing can be done about it.
CREATE MACRO gloss.results(of) AS TABLE
SELECT schema_name, kind, part, object_name, column_name, measure,
       arg_max_null(value, built_snapshot_id) AS value, arg_max_null(error, built_snapshot_id) AS error, max(built_snapshot_id) AS built_snapshot_id,
       arg_max(snapshot_id, built_snapshot_id) AS snapshot_id
FROM gloss._lib.rows(of, 'result') r
WHERE r.kind <> 'check' AND EXISTS (FROM gloss._lib.here o WHERE o.thing.schema_name = lower(of) AND o.thing.part = IF(r.kind = 'build', lower(r.part), '') AND o.thing.object_name = lower(r.object_name))
GROUP BY ALL HAVING kind <> 'filters' OR error IS NOT NULL;

-- The result of each check of a source or output, a view in _checks: the rows it finds or the DuckDB error, and the
-- snapshot the result is of. The server runs a check when its result is read (`gloss_check`, a function compiled into
-- the server) and keeps the result in memory under the check and the snapshot: a second read at the same snapshot
-- runs nothing. A check that reads a file has no result at a snapshot, because the file can be replaced or removed
-- without one. The server runs such a check after each load of its schema and records the result with the load
-- (plan/delivery.sql). That result is returned while the load is the latest successful load of the schema and the
-- check view is not newer than the load.
-- The server runs a check with the variable set: a check that asks for the result of a check would ask for its own
-- without end, so it gets the error as its result.
CREATE VIEW gloss._lib.check_views AS FROM gloss._lib.tables WHERE kind = 'view' AND part = '_checks';
CREATE MACRO gloss._lib.last_delivery(of) AS TABLE
SELECT max(snapshot_id)::BIGINT AS loaded FROM gloss._lib.rows(of, 'result') WHERE kind = 'build' AND error IS NULL;
CREATE MACRO gloss._lib.checks_in(of) AS TABLE
SELECT o.schema_name, o.part, o.object_name, coalesce(d.built_snapshot_id, s.id::BIGINT) AS snapshot_id,
       CASE WHEN getvariable('gloss_in_check') THEN error('A check cannot read the result of a check.')
            WHEN d.built_snapshot_id IS NOT NULL THEN {'rows_found': d.value::BIGINT, 'error': d.error}
            ELSE gloss_check(o.schema_name, o.object_name, s.id::BIGINT) END AS found
FROM gloss._lib.check_views o CROSS JOIN gloss._lib.snapshot s
LEFT JOIN (FROM gloss._lib.rows(of, 'result') WHERE kind = 'check' AND built_snapshot_id = (FROM gloss._lib.last_delivery(of))) d
  ON d.object_name = o.object_name AND d.built_snapshot_id >= o.snapshot_id
WHERE o.schema_name = of;

-- Each check with its rule where one is recorded, its result, and the statement that counts its rows now. Add
-- AT (VERSION => n) after the name in `sql` for its state at an earlier snapshot.
CREATE MACRO gloss.checks(of) AS TABLE
SELECT schema_name, part, object_name, f.value->>'rule' AS rule, f.value->>'severity' AS severity, f.value->>'dimension' AS dimension,
       c.found.rows_found, c.found.error, c.snapshot_id,
       'SELECT count(*) AS rows_found FROM ' || gloss._lib.sql_name(schema_name, part, object_name) AS sql
FROM gloss._lib.checks_in(of) c LEFT JOIN (FROM gloss._lib.facts(of) WHERE property = 'check' AND column_name = '') f USING (schema_name, part, object_name);

-- What of a source or an output nobody stated yet: the rows of the contract without a value. Of the contract itself
-- its owner, and of an output what was asked for (`specification`). For each table and each view: what one row is,
-- what identifies it, whether it is a fact or a dimension, the kind of a fact. For the columns people read, those
-- of an output's views and those of a source's tables that a view names (the server's row views aside): a number without a role (nobody said
-- whether it may be summed), and a measure's unit and how it adds up; for each of these columns its description, and for
-- a view's column its derivation.
-- A column of a table no view names is not listed: it is described when something reads it. A text or a date
-- needs no role to be read rightly, so none is asked for. Nothing is wrong where a row stands here: it is what
-- someone who builds on it or reads it cannot know yet. `stated`: the rows of gloss._lib.facts(of) as a list.
CREATE MACRO gloss._lib.not_stated(of, stated) AS TABLE
WITH o AS (SELECT object_name, kind FROM gloss._lib.tables WHERE schema_name = of AND part = ''),
f AS MATERIALIZED (SELECT s.object_name, s.column_name, s.property, s.value->>'$' AS said FROM (SELECT unnest(stated) AS s) WHERE s.part = ''),
named AS (SELECT DISTINCT o.object_name, e.in_column FROM gloss_model.column_edge e JOIN gloss._lib.here o ON o.thing = e.needs
          WHERE o.schema_name = of AND o.part = '' AND e.thing.part <> '_rows' AND e.in_column <> ''),
c AS (SELECT n.object_name, n.column_name, n.kind,
             regexp_matches(n.column_type, '^(u?(tiny|small|big|huge)?int|integer|double|float|decimal|real|numeric)') AS number,
             (SELECT any_value(said) FROM f WHERE (f.object_name, f.column_name, f.property) = (n.object_name, n.column_name, 'role')) AS role
      FROM gloss.columns n WHERE n.schema_name = of AND n.part = ''
        AND (n.kind = 'view' OR (n.object_name, n.column_name) IN (FROM named))),
expected AS (
    SELECT '' AS object_name, '' AS column_name, unnest(['owner','specification']) AS property
    UNION ALL
    SELECT object_name, '', unnest(['grain','role','key']) FROM o
    UNION ALL
    SELECT object_name, '', 'fact_type' FROM f SEMI JOIN o USING (object_name) WHERE column_name = '' AND property = 'role' AND said = 'fact'
    UNION ALL
    SELECT object_name, column_name, unnest(list_concat(
        ['description'], IF(kind = 'view', ['derivation'], []), IF(number, ['role'], []),
        IF(role = 'measure', ['unit','additivity'], []))) FROM c
), covered AS (
    SELECT object_name, column_name, property FROM f
    UNION ALL SELECT object_name, '', 'key' FROM gloss._lib.keys_in(of, stated)
    UNION ALL SELECT '', '', 'specification' FROM f WHERE object_name = '' AND property = 'source'
)
SELECT of AS schema_name, * FROM expected ANTI JOIN covered USING (object_name, column_name, property)
ORDER BY object_name, column_name, property;

-- The lines of its files a source's newest load left out, per build view: what the engine's reader rejected, with
-- the line as it stood in the file. Only of a build view that reads with `store_rejects = true`; without it a
-- line that does not fit stops the load. A load the engine stopped later left no line out: nothing was loaded.
CREATE MACRO gloss.rejected(of) AS TABLE
SELECT j.schema_name, j.part, j.object_name, j.file, j.line, j.column_name, j.error_type, j.csv_line, j.error_message, j.built_snapshot_id
FROM gloss._lib.rows(of, 'rejected') j
JOIN gloss.results(of) r ON r.kind = 'build' AND (r.part, r.object_name, r.built_snapshot_id) = (j.part, j.object_name, j.built_snapshot_id)
ORDER BY j.part, j.object_name, j.file, j.line, j.column_name;

-- The views of a source or contract that name a column a table no longer has (dropped, or renamed), from the server's
-- model (gloss_model.gone), with who took the column away and why. Only views that name it; those above them the engine
-- refuses.
CREATE MACRO gloss.broken_views(of) AS TABLE
SELECT v.schema_name, v.part, v.object_name, t.schema_name AS in_schema, t.part AS in_part, t.object_name AS in_object, g.column_name,
       (SELECT n.column_name FROM __ducklake_metadata_lake.ducklake_column n WHERE (n.table_id, n.column_id, n.begin_snapshot) = (c.table_id, c.column_id, c.snapshot_id)) AS renamed_to,
       c.snapshot_id, n.author, n.commit_message AS reason
FROM gloss_model.gone g JOIN gloss._lib.here v USING (thing) JOIN gloss._lib.here t ON t.thing = g.needs
JOIN (SELECT table_id, column_name, max(end_snapshot) AS snapshot_id, arg_max(column_id, end_snapshot) AS column_id
      FROM __ducklake_metadata_lake.ducklake_column WHERE end_snapshot IS NOT NULL AND parent_column IS NULL GROUP BY 1, 2) c
  ON c.table_id = t.object_id AND c.column_name = g.column_name
JOIN __ducklake_metadata_lake.ducklake_snapshot_changes n ON n.snapshot_id = c.snapshot_id
WHERE v.schema_name = of
ORDER BY v.part, v.object_name, in_schema, in_part, in_object, g.column_name;

-- 4. The contract.
-- Whether its owner accepted a contract: `active` where a person stated `status` `active` on the schema and it still
-- stands there, else `draft`, with who and in which snapshot. What is accepted is the contract's terms. A delivery
-- changes rows, never the status: how the data holds against the terms is what the checks and filters say.
CREATE MACRO gloss._lib.accepted(of) AS TABLE
SELECT CASE WHEN a.stands THEN 'active' ELSE 'draft' END AS status,
       CASE WHEN a.stands THEN a.said.snapshot_id END AS accepted_snapshot,
       CASE WHEN a.stands THEN (SELECT author FROM __ducklake_metadata_lake.ducklake_snapshot_changes n WHERE n.snapshot_id = a.said.snapshot_id) END AS accepted_by
-- `said`: the last time a person said active. It stands while no row after it says anything else.
FROM (SELECT said, said IS NOT NULL AND (other IS NULL OR other < said) AS stands
      FROM (SELECT max({'snapshot_id': r.snapshot_id, 'rowid': r.rowid}) FILTER (n.author LIKE 'person:%' AND r.comment->>'status' = 'active') AS said,
                   max({'snapshot_id': r.snapshot_id, 'rowid': r.rowid}) FILTER (r.comment->>'status' IS DISTINCT FROM 'active') AS other
            FROM gloss._lib.rows(of, 'schema_comment') r JOIN __ducklake_metadata_lake.ducklake_snapshot_changes n USING (snapshot_id))) a;

-- The contract of a source or an output. One row for the schema, then one per table and view, each followed by its
-- columns in their order, then its build views and checks. A column has a row where a term is stated on it or a
-- question names it; the row of its table or view lists the other columns with their types (`columns_not_stated`):
-- a wide table nobody described yet is one row, not one per column.
-- `terms`: the terms of the row as one JSON object, `{"<property>": {"value": ..., "basis": ...}}`. A term is a
-- metadata entry (gloss._lib.facts) or a property that is not recorded yet, with the value null
-- (gloss._lib.not_stated). `basis`: `decided` (a person recorded it or decided the question that names it), else
-- `measured` (the server validates it against the data after every change), else `assumed` (an agent recorded it
-- and nothing validates it). A term also names the latest question about it (`question_id`) and what the vocabulary
-- does not define (`problem`). On the row of the schema, `status` says whether the owner accepted the contract
-- (gloss._lib.accepted), and `upstream` lists the schemas that its tables and views read, through views and loads:
-- each has its own contract.
-- `type`: the type of a column. `questions`: a reference to each question about the row (gloss._lib.subjects), open
-- and answered, in the order they were asked: its `question_id`, the `property` where it names a term, the view it
-- shows to the owner (`proposal`), who asked and, once it is answered, who answered. gloss.questions has the
-- question itself: its text, the evidence, what was shown and the answer.
-- `result`: on a table of a source the outcome of its latest load (gloss.results), with the statement that compares
-- the load with the table before it (`query`); on a check the outcome of its latest run: the rows or the DuckDB
-- error, and the snapshot that was read.
-- `snapshot_id`: the snapshot that recorded the terms of the row. A row is one comment, so its terms have one
-- snapshot; lake.snapshots() has its author and reason. `changed_since`: the row was recorded, defined, asked about
-- or answered after the owner accepted the contract.
CREATE MACRO gloss.contract(of) AS TABLE
WITH RECURSIVE f AS MATERIALIZED (FROM gloss._lib.facts(of) WHERE property NOT IN ('status', 'upstream')),
-- the same rows as one list, for the macros that take them (a name no macro uses inside)
contract_facts AS MATERIALIZED (SELECT list(f) AS stated FROM f),
a AS MATERIALIZED (FROM gloss._lib.accepted(of)),
c AS MATERIALIZED (SELECT part, object_name, column_name, column_order, column_type FROM gloss.columns WHERE schema_name = of AND part IN ('', '_build', '_checks')),
o AS MATERIALIZED (SELECT part, object_name, snapshot_id FROM gloss._lib.tables WHERE schema_name = of AND part IN ('', '_build', '_checks')),
r AS MATERIALIZED (FROM gloss.results(of)),
-- a reference to each question, once for each thing or term it names, on the row of that thing
asked AS MATERIALIZED (
  SELECT q.question_id, q.proposal, q.snapshot_id AS asked_in, coalesce(q.answered_snapshot, q.snapshot_id) AS newest,
         coalesce(s.part, '') AS part, coalesce(s.object_name, '') AS object_name, coalesce(s.column_name, '') AS column_name, s.property,
         json_merge_patch('{}', json_object('question_id', q.question_id, 'property', s.property, 'proposal', q.proposal, 'asked_by', q.asked_by, 'answered_by', q.answered_by)) AS entry
  FROM gloss.questions(of) q LEFT JOIN gloss._lib.subjects(of) s USING (question_id)),
-- everything the tables and views of the schema read, through views and through the views that fill tables
reads(thing) AS (
  SELECT thing FROM gloss._lib.here WHERE schema_name = of
  UNION
  SELECT e.needs FROM reads r JOIN gloss_model.edge e ON e.thing = r.thing),
term AS (
  SELECT f.part, f.object_name, f.column_name, f.property,
         json_merge_patch(json_object('value', f.value), json_object('basis', CASE WHEN f.decided THEN 'decided' WHEN f.measured THEN 'measured' ELSE 'assumed' END,
           'question_id', f.question_id, 'problem', f.problem)) AS term
  FROM f
  UNION ALL
  SELECT '', '', '', 'status', json_merge_patch(json_object('value', a.status), json_object('basis', CASE WHEN a.status = 'active' THEN 'decided' END,
           'accepted_by', a.accepted_by, 'accepted_snapshot', a.accepted_snapshot)) FROM a
  UNION ALL
  SELECT '', '', '', 'upstream', json_object('value', list(DISTINCT thing.schema_name ORDER BY thing.schema_name))
  FROM reads WHERE thing.schema_name NOT IN (of, 'gloss') AND thing.schema_name IN (SELECT lower(schema_name) FROM gloss.schemas) HAVING count(*) > 0
  UNION ALL
  SELECT '', u.object_name, u.column_name, u.property, json_merge_patch(json_object('value', NULL), json_object('question_id',
           (SELECT arg_max(q.question_id, (q.asked_in, q.question_id)) FROM asked q
            WHERE q.proposal IS NULL AND (q.part, q.object_name, q.column_name, q.property) = ('', u.object_name, u.column_name, u.property))))
  FROM gloss._lib.not_stated(of, (SELECT stated FROM contract_facts)) u),
-- the latest load of each table, on the row of the table that the build view names, and the result of each check
outcome AS (
  SELECT t.target[2] AS part, t.target[3] AS object_name, r.built_snapshot_id,
         json_object('rows_delivered', r.value::BIGINT, 'error', r.error, 'problem', CASE WHEN r.error IS NOT NULL THEN 'the load failed: the table is unchanged' END,
                     -- a load is one transaction: the snapshot that recorded its outcome is the snapshot of its rows
                     'query', CASE WHEN r.error IS NULL THEN 'FROM gloss.load_change(' || gloss._lib.lit(t.target[1]) || ', ' || gloss._lib.lit(t.target[3]) || ', ' || r.snapshot_id || ', ' || r.snapshot_id || ')' END) AS result
  FROM gloss_model.target t JOIN r ON r.kind = 'build' AND (r.part, r.object_name) = (t.part, t.object_name)
  WHERE t.schema_name = of
  UNION ALL
  SELECT part, object_name, snapshot_id, to_json(found) FROM gloss._lib.checks_in(of)),
-- a column has a row where something is stated about it or a question names it
place AS (
  SELECT '' AS part, '' AS object_name, '' AS column_name
  UNION SELECT part, object_name, '' FROM o
  UNION SELECT part, object_name, column_name FROM f
  UNION SELECT part, object_name, column_name FROM asked
  UNION SELECT part, object_name, '' FROM outcome),
-- the other columns of a table or view, on its row
rest AS (
  SELECT c.part, c.object_name, '' AS column_name, to_json(map_from_entries(list((c.column_name, c.column_type) ORDER BY c.column_order))) AS columns_not_stated
  FROM c ANTI JOIN place USING (part, object_name, column_name) WHERE c.part = '' GROUP BY ALL)
SELECT * EXCLUDE (column_order) FROM (
  SELECT of AS schema_name, p.part, p.object_name, p.column_name, CASE WHEN p.part = '' THEN c.column_type END AS type,
         coalesce(t.terms, '{}'::JSON) AS terms, n.columns_not_stated, coalesce(q.questions, '[]'::JSON) AS questions, m.result, s.snapshot_id,
         coalesce(greatest(s.snapshot_id, q.newest, o.snapshot_id) > a.accepted_snapshot, false) AS changed_since,
         coalesce(c.column_order, 0) AS column_order
  FROM place p
  LEFT JOIN c USING (part, object_name, column_name)
  LEFT JOIN o USING (part, object_name)
  LEFT JOIN (SELECT part, object_name, column_name, to_json(map_from_entries(list((property, term) ORDER BY property))) AS terms
             FROM term GROUP BY ALL) t USING (part, object_name, column_name)
  LEFT JOIN rest n USING (part, object_name, column_name)
  LEFT JOIN (SELECT part, object_name, column_name, max(snapshot_id) AS snapshot_id FROM f GROUP BY ALL) s USING (part, object_name, column_name)
  LEFT JOIN (SELECT part, object_name, column_name, to_json(list(entry ORDER BY asked_in, question_id, property)) AS questions, max(newest) AS newest
             FROM asked GROUP BY ALL) q USING (part, object_name, column_name)
  LEFT JOIN (SELECT part, object_name, '' AS column_name,
                    json_merge_patch('{}', json_merge_patch(arg_max(result, built_snapshot_id), json_object('snapshot_id', max(built_snapshot_id)))) AS result
             FROM outcome GROUP BY ALL) m USING (part, object_name, column_name)
  CROSS JOIN a)
ORDER BY object_name <> '', part <> '', part, object_name, column_order, column_name;
