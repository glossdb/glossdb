-- Reads over DuckLake's own record (__ducklake_metadata_lake) and the ledger. Nothing here is stored.
CREATE MACRO gloss.ident(x) AS '"' || replace(x, '"', '""') || '"';
-- A name of two parts as one text, a part quoted where it holds a dot or a quote; and the parts of such a text.
CREATE MACRO gloss.name(s, o) AS concat_ws('.', CASE WHEN regexp_full_match(s, '[^."]+') THEN s ELSE gloss.ident(s) END,
                                                 CASE WHEN regexp_full_match(o, '[^."]+') THEN o ELSE gloss.ident(o) END);
CREATE MACRO gloss.name_parts(t) AS list_transform(regexp_extract_all(t, '"(?:[^"]|"")*"|[^."]+'),
                                                   lambda p: CASE WHEN p[1] = '"' THEN replace(p[2:-2], '""', '"') ELSE p END);
CREATE MACRO gloss.sql_name(s, p, o) AS
  concat_ws('.', gloss.ident(s), CASE WHEN p <> '' THEN gloss.ident(p) END, gloss.ident(o));

CREATE MACRO gloss.lit(x) AS '''' || replace(x, '''', '''''') || '''';

-- A schema by its parts: the top-level schema (a source or a contract) and the part (_build, _checks, or '').
CREATE VIEW gloss.schema_path AS
WITH s AS (SELECT schema_id, arg_max(schema_name, begin_snapshot) AS name, arg_max(parent_schema_id, begin_snapshot) AS parent
           FROM __ducklake_metadata_lake.ducklake_schema GROUP BY 1)
SELECT s.schema_id, coalesce(p.name, s.name) AS schema_name, CASE WHEN p.name IS NULL THEN '' ELSE s.name END AS part
FROM s LEFT JOIN s p ON p.schema_id = s.parent;

-- Every table and view the lake ever held, under its newest name; `live` while it exists. `snapshot_id`: the
-- snapshot that created it or last redefined it, not a change of its rows.
CREATE VIEW gloss.object AS
SELECT o.id AS object_id, o.kind, p.schema_name, p.part, o.object_name, o.changed AS snapshot_id, o.live
FROM (SELECT table_id AS id, 'table' AS kind, arg_max(schema_id, begin_snapshot) AS schema_id,
             arg_max(table_name, begin_snapshot) AS object_name, max(begin_snapshot) AS changed, bool_or(end_snapshot IS NULL) AS live
      FROM __ducklake_metadata_lake.ducklake_table GROUP BY 1
      UNION ALL
      SELECT view_id, 'view', arg_max(schema_id, begin_snapshot), arg_max(view_name, begin_snapshot), max(begin_snapshot), bool_or(end_snapshot IS NULL)
      FROM __ducklake_metadata_lake.ducklake_view GROUP BY 1) o
JOIN gloss.schema_path p USING (schema_id);

-- The columns of each live table and view, in order. DuckLake records a table's columns and not a view's: those are
-- the engine's, as it binds the view now. A view the engine no longer accepts has none here.
CREATE VIEW gloss.column_now AS
SELECT o.schema_name, o.part, o.object_name, c.column_name, c.column_order, c.column_type
FROM __ducklake_metadata_lake.ducklake_column c JOIN gloss.object o ON o.object_id = c.table_id
WHERE c.end_snapshot IS NULL AND c.parent_column IS NULL AND o.live
UNION ALL
SELECT o.schema_name, o.part, o.object_name, c.column_name, c.column_index, lower(c.data_type)
FROM duckdb_columns() c JOIN gloss.object o
  ON o.live AND o.kind = 'view' AND c.table_name = o.object_name AND c.schema_name = o.schema_name || CASE WHEN o.part = '' THEN '' ELSE '.' || o.part END
WHERE c.database_name = 'lake';

-- Every comment ever stated, by name: on a table or view, on a column of either, on a schema (the one table of ours).
CREATE VIEW gloss.comment AS
SELECT o.schema_name, o.part, o.object_name, '' AS column_name, t.begin_snapshot AS snapshot_id, t.value AS comment
FROM __ducklake_metadata_lake.ducklake_tag t JOIN gloss.object o ON o.object_id = t.object_id WHERE t.key = 'comment'
UNION ALL
SELECT o.schema_name, o.part, o.object_name, c.column_name, t.begin_snapshot, t.value
FROM __ducklake_metadata_lake.ducklake_column_tag t JOIN gloss.object o ON o.object_id = t.table_id
JOIN (SELECT table_id, column_id, arg_max(column_name, begin_snapshot) AS column_name
      FROM __ducklake_metadata_lake.ducklake_column GROUP BY 1, 2) c USING (table_id, column_id)
WHERE t.key = 'comment'
UNION ALL
SELECT o.schema_name, o.part, o.object_name, t.column_name, t.begin_snapshot, t.value
FROM __ducklake_metadata_lake.ducklake_view_column_tag t JOIN gloss.object o ON o.object_id = t.view_id WHERE t.key = 'comment'
UNION ALL
SELECT schema_name, '', '', '', snapshot_id, comment::VARCHAR FROM gloss.schema_comment;

-- A fact as it stands: the newest comment under a name that exists, one row per key, with who and why.
-- A column's fact ends with the column. On a view the engine no longer accepts no column is known, so its facts stand.
-- A comment that is not a JSON object is a description in plain words.
CREATE VIEW gloss.fact_now AS
SELECT c.schema_name, c.part, c.object_name, c.column_name, k.key AS property, k.value,
       c.snapshot_id, n.author, n.commit_message AS reason
FROM (FROM gloss.comment QUALIFY row_number() OVER (PARTITION BY schema_name, part, object_name, column_name ORDER BY snapshot_id DESC) = 1) c
JOIN __ducklake_metadata_lake.ducklake_snapshot_changes n USING (snapshot_id),
     json_each(CASE WHEN c.comment IS NULL THEN '{}' WHEN coalesce(TRY(json_type(c.comment)), '') = 'OBJECT' THEN c.comment ELSE json_object('description', c.comment)::VARCHAR END) k
WHERE c.object_name = '' OR (EXISTS (FROM gloss.object o WHERE o.live AND (o.schema_name, o.part, o.object_name) = (c.schema_name, c.part, c.object_name))
  AND (c.column_name = ''
       OR EXISTS (FROM gloss.column_now n WHERE (n.schema_name, n.part, n.object_name, n.column_name) = (c.schema_name, c.part, c.object_name, c.column_name))
       OR NOT EXISTS (FROM gloss.column_now n WHERE (n.schema_name, n.part, n.object_name) = (c.schema_name, c.part, c.object_name))));

-- The stated key of a table or an output: the columns that say which thing a row is about. An output states it
-- on itself; a table has the key of the view that fills it.
CREATE VIEW gloss.key_now AS
SELECT schema_name, object_name, TRY_CAST(value AS VARCHAR[]) AS key FROM gloss.fact_now
WHERE part = '' AND column_name = '' AND object_name <> '' AND property = 'key' AND json_type(value) = 'ARRAY'
UNION
SELECT t.value->>0, t.value->>-1, TRY_CAST(k.value AS VARCHAR[])
FROM gloss.fact_now t JOIN gloss.fact_now k USING (schema_name, part, object_name, column_name)
WHERE t.property = 'table' AND k.property = 'key' AND t.column_name = '' AND t.object_name <> ''
  AND json_type(t.value) = 'ARRAY' AND json_type(k.value) = 'ARRAY' AND (json_array_length(t.value) = 2 OR t.value->>1 = '');

-- The newest outcome of each thing the server did that the lake does not show by itself: a load, a row view.
-- Not the row stored last: another process may store an older outcome later.
-- A row view the engine refused has no later outcome of its own: its failure ends when the view was written after it,
-- or when what it watches is gone. The lake shows both.
CREATE VIEW gloss.result_now AS
SELECT r.* FROM (
  SELECT kind, schema_name, part, object_name, column_name, measure,
         arg_max_null(value, built_snapshot_id) AS value, arg_max_null(error, built_snapshot_id) AS error, max(built_snapshot_id) AS built_snapshot_id
  FROM gloss.result GROUP BY ALL) r
WHERE NOT (r.kind = 'filters' AND (
  EXISTS (FROM gloss.object v WHERE v.live AND v.snapshot_id > r.built_snapshot_id
          AND (v.schema_name, v.part, v.object_name) = (r.schema_name, r.part, r.object_name))
  OR NOT EXISTS (FROM gloss.object w WHERE w.live AND (w.schema_name, w.part, w.object_name || '_checked') = (r.schema_name, '', r.object_name))));

-- A rule a stated fact brings: the rows of a column that break it. One macro per property that has one.
-- `stated` is the comment's value; where it names another column of the row ({"column": ...}), `r` holds that column.
CREATE MACRO gloss.bound(stated, r) AS CASE WHEN json_type(stated) = 'OBJECT' THEN to_json(r)->>(stated->>'column') ELSE stated->>'$' END;
-- Two values are compared as numbers where both are numbers (1 and 1.00 are the same, 2.5 is not 3), as given otherwise.
CREATE MACRO gloss.number(x) AS TRY_CAST(x::VARCHAR AS DOUBLE);
CREATE MACRO gloss.same(a, b) AS coalesce(gloss.number(a) = gloss.number(b), a::VARCHAR = b::VARCHAR);
CREATE MACRO gloss.breaks_required(v, stated, r := NULL) AS v IS NULL AND CASE WHEN json_type(stated) = 'OBJECT'
  THEN gloss.same(to_json(r)->>(stated->'when'->>'column'), stated->'when'->>'is') ELSE stated::BOOLEAN END;
CREATE MACRO gloss.breaks_allowed_values(v, stated, r := NULL) AS v IS NOT NULL
  AND NOT list_bool_or(list_transform(stated::VARCHAR[], lambda x: gloss.same(x, v)));
CREATE MACRO gloss.breaks_minimum(v, stated, r := NULL) AS
  coalesce(gloss.number(v) < gloss.number(gloss.bound(stated, r)), v < cast_to_type(gloss.bound(stated, r), v));
CREATE MACRO gloss.breaks_maximum(v, stated, r := NULL) AS
  coalesce(gloss.number(v) > gloss.number(gloss.bound(stated, r)), v > cast_to_type(gloss.bound(stated, r), v));
CREATE MACRO gloss.breaks_pattern(v, stated, r := NULL) AS NOT regexp_matches(v::VARCHAR, stated->>'$');
-- A relationship reads another table, so the row view holds it as a query of its own and no macro: the table a
-- stated `references` names, by its parts.
CREATE MACRO gloss.referenced(stated) AS {
  'schema_name': string_split(stated->>'table', '.')[1],
  'part': CASE WHEN len(string_split(stated->>'table', '.')) > 2 THEN string_split(stated->>'table', '.')[2] ELSE '' END,
  'object_name': string_split(stated->>'table', '.')[-1]};

-- For people and agents: each check with its rule, and the statement that gives its state when it is run.
-- Add AT (VERSION => n) after the name for its state at an earlier snapshot.
CREATE VIEW gloss.check_state AS
SELECT f.schema_name, f.part, f.object_name, f.value->>'rule' AS rule, f.value->>'severity' AS severity, f.value->>'dimension' AS dimension,
       'SELECT count(*) AS rows_found FROM ' || gloss.sql_name(f.schema_name, f.part, f.object_name) AS sql
FROM gloss.fact_now f WHERE f.property = 'check' AND f.column_name = '' AND f.object_name <> '';

-- The owner's side. All of it is read; nothing is stored for it.

-- A question nobody has decided yet: every column of gloss.question, with who asked and when, and what was
-- said on it since without deciding it.
CREATE VIEW gloss.question_open AS
SELECT q.question_id, q.subjects, q.question, q.evidence, q.form, q.proposal, n.author AS asked_by, n.snapshot_id,
       (SELECT list({'by': m.author, 'remark': r.remark} ORDER BY r.snapshot_id)
        FROM gloss.remark r JOIN __ducklake_metadata_lake.ducklake_snapshot_changes m ON m.snapshot_id = r.snapshot_id
        WHERE r.question_id = q.question_id) AS remarks
FROM gloss.question q JOIN __ducklake_metadata_lake.ducklake_snapshot_changes n ON n.snapshot_id = q.snapshot_id
WHERE NOT EXISTS (FROM gloss.decision d WHERE d.question_id = q.question_id);

-- A term of a contract: a stated fact about a contract, one of its tables or columns, with what it rests on.
-- decided: a person stated it, or its comment names a person's decision. measured: it is a stated filter, so the
-- row view marks the rows that break it. assumed: an agent stated it and nothing watches it.
CREATE VIEW gloss.term AS
SELECT f.schema_name, f.object_name, f.column_name, f.property, f.value, f.author, f.reason, d.value->>'$' AS decision,
       CASE WHEN f.author LIKE 'person:%' OR d.value IS NOT NULL THEN 'decided' WHEN ('breaks_' || f.property IN (SELECT function_name FROM duckdb_functions() WHERE schema_name = 'gloss') OR f.property = 'references') AND f.column_name <> '' THEN 'measured' ELSE 'assumed' END AS basis
FROM gloss.fact_now f
SEMI JOIN (FROM gloss.fact_now WHERE property = 'purpose' AND object_name = '') c USING (schema_name)
LEFT JOIN gloss.fact_now d ON d.property = 'decision' AND (d.schema_name, d.part, d.object_name, d.column_name) = (f.schema_name, f.part, f.object_name, f.column_name)
WHERE f.part = '' AND f.property NOT IN ('decision', 'reason');

-- A contract as it stands, its facts side by side. Nothing is rolled into one figure: that is the owner's to say.
CREATE VIEW gloss.contract_state AS
SELECT t.schema_name,
       count(*) FILTER (basis = 'decided') AS terms_decided, count(*) FILTER (basis = 'measured') AS terms_measured,
       count(*) FILTER (basis = 'assumed') AS terms_assumed,
       (SELECT count(*) FROM gloss.check_state c WHERE c.schema_name = t.schema_name) AS checks,
       (SELECT count(*) FROM gloss.question_open q WHERE list_contains(list_transform(q.subjects, lambda s: s[1]), t.schema_name)) AS questions_open
FROM gloss.term t GROUP BY 1;

-- The snapshot that last changed what a name stands for: a table's rows, shape or comment, a view's query, the
-- name coming or going. `caller_snapshot_id` leaves out what the server's runs wrote. Of the lake's snapshots, only those after
-- the oldest last run are read: before it, every source and contract was up to date.
CREATE VIEW gloss.last_change AS
WITH since AS (SELECT coalesce(min(b), -1) AS s FROM (SELECT max(built_snapshot_id) AS b FROM gloss.run GROUP BY schema_name)),
who AS (SELECT snapshot_id, author FROM __ducklake_metadata_lake.ducklake_snapshot_changes),
named AS (
  SELECT schema_id, table_name AS object_name, 'table' AS kind, table_id AS id, begin_snapshot, end_snapshot FROM __ducklake_metadata_lake.ducklake_table
  UNION ALL SELECT schema_id, view_name, 'view', view_id, begin_snapshot, end_snapshot FROM __ducklake_metadata_lake.ducklake_view),
touched AS (
  SELECT unnest(e.value)::BIGINT AS id, max(snapshot_id) AS snapshot_id, max(snapshot_id) FILTER (author IS DISTINCT FROM 'server') AS caller_snapshot_id
  FROM (SELECT snapshot_id, author, unnest(map_entries(changes)) AS e FROM lake.snapshots() WHERE snapshot_id > (SELECT s FROM since))
  WHERE e.key IN ('tables_inserted_into', 'tables_deleted_from', 'tables_altered', 'inlined_insert', 'inlined_delete', 'views_altered') GROUP BY 1)
SELECT p.schema_name, p.part, n.object_name, arg_max(n.kind, n.begin_snapshot) AS kind, bool_or(n.end_snapshot IS NULL) AS live,
       max(greatest(n.begin_snapshot, coalesce(n.end_snapshot, 0), CASE WHEN n.end_snapshot IS NULL THEN coalesce(t.snapshot_id, 0) ELSE 0 END)) AS snapshot_id,
       max(greatest(CASE WHEN b.author IS DISTINCT FROM 'server' THEN n.begin_snapshot ELSE 0 END,
                    CASE WHEN n.end_snapshot IS NOT NULL AND e.author IS DISTINCT FROM 'server' THEN n.end_snapshot ELSE 0 END,
                    CASE WHEN n.end_snapshot IS NULL THEN coalesce(t.caller_snapshot_id, 0) ELSE 0 END)) AS caller_snapshot_id
FROM named n JOIN gloss.schema_path p USING (schema_id) LEFT JOIN touched t USING (id)
LEFT JOIN who b ON b.snapshot_id = n.begin_snapshot LEFT JOIN who e ON e.snapshot_id = n.end_snapshot
WHERE p.schema_name <> 'gloss' GROUP BY p.schema_name, p.part, n.object_name;

-- The graph: who reads whom. One row per live view and each table or view its text names, from the engine's
-- parser. A name without a schema is in the view's own; a first part that is no catalog is a schema with a part
-- (`<schema>._build.<view>`). A row view of ours reads its table and the tables of its relationships; its text is not parsed.
CREATE VIEW gloss.edge AS
FROM (
SELECT o.schema_name, o.part, o.object_name,
       CASE WHEN n.c NOT IN ('', 'lake') THEN n.c WHEN n.s <> '' THEN n.s ELSE o.schema_name END AS in_schema,
       CASE WHEN n.c NOT IN ('', 'lake') THEN n.s WHEN n.s <> '' THEN '' ELSE o.part END AS in_part, n.n AS in_object
FROM gloss.object o JOIN __ducklake_metadata_lake.ducklake_view v ON v.view_id = o.object_id AND v.end_snapshot IS NULL,
     LATERAL (SELECT t.value->>'catalog_name' AS c, t.value->>'schema_name' AS s, t.value->>'table_name' AS n
              FROM json_tree(json_serialize_sql(v.sql)::JSON) t WHERE t.type = 'OBJECT' AND t.value->>'type' = 'BASE_TABLE') n
WHERE o.live AND o.schema_name <> 'gloss' AND NOT (o.part = '_checks' AND o.object_name LIKE '%\_checked' ESCAPE '\')) e
-- a name the parser gives that is no table or view of the lake is a name inside the query (a WITH clause)
WHERE EXISTS (FROM gloss.object x WHERE x.live AND (x.schema_name, x.part, x.object_name) = (e.in_schema, e.in_part, e.in_object))
UNION ALL
SELECT schema_name, part, object_name, schema_name, '', regexp_replace(object_name, '_checked$', '')
FROM gloss.object WHERE live AND kind = 'view' AND part = '_checks' AND object_name LIKE '%\_checked' ESCAPE '\'
UNION ALL
-- and the tables its stated relationships name
SELECT f.schema_name, '_checks', f.object_name || '_checked', gloss.referenced(f.value).schema_name, gloss.referenced(f.value).part, gloss.referenced(f.value).object_name
FROM gloss.fact_now f WHERE f.property = 'references' AND f.part = '' AND f.column_name <> '' AND json_type(f.value) = 'OBJECT';

-- The graph, followed to the end: everything a view reads, through every view between, and the view itself.
-- The edges are worked out once per query; every question about what depends on what is a join on this.
CREATE VIEW gloss.reads AS
WITH RECURSIVE e AS MATERIALIZED (FROM gloss.edge), r AS (
  FROM e
  UNION
  SELECT r.schema_name, r.part, r.object_name, e.in_schema, e.in_part, e.in_object
  FROM r JOIN e ON (e.schema_name, e.part, e.object_name) = (r.in_schema, r.in_part, r.in_object))
FROM r
UNION ALL
SELECT schema_name, part, object_name, schema_name, part, object_name FROM gloss.object WHERE live AND kind = 'view' AND schema_name <> 'gloss';

-- A source or a contract, and whether what is stored for it is up to date: its last run read a snapshot that is not
-- older than the last change in its own schema (by a person or an agent) and in what its views read elsewhere.
-- `reads_out_of_date`: something it reads is itself not up to date.
CREATE VIEW gloss.build_state AS
WITH own AS (
  SELECT schema_name, max(caller_snapshot_id) AS s FROM gloss.last_change GROUP BY 1
  UNION ALL SELECT schema_name, max(snapshot_id) FROM gloss.schema_comment GROUP BY 1
  UNION ALL SELECT schema_name, max(snapshot_id) FROM gloss.load GROUP BY 1),
rd AS (SELECT r.schema_name, r.in_schema, max(c.snapshot_id) AS s FROM gloss.reads r JOIN gloss.last_change c ON (c.schema_name, c.part, c.object_name) = (r.in_schema, r.in_part, r.in_object)
       WHERE r.in_schema <> r.schema_name GROUP BY 1, 2),
x AS (
  SELECT u.schema_name, (SELECT max(built_snapshot_id) FROM gloss.run r WHERE r.schema_name = u.schema_name) AS built_snapshot_id,
         greatest(coalesce((SELECT max(s) FROM own WHERE own.schema_name = u.schema_name), 0),
                  coalesce((SELECT max(s) FROM rd WHERE rd.schema_name = u.schema_name), 0)) AS changed_snapshot_id
  FROM (SELECT DISTINCT schema_name FROM gloss.schema_path WHERE schema_name NOT IN ('gloss', 'main')) u)
SELECT x.schema_name, x.built_snapshot_id, x.changed_snapshot_id, coalesce(x.built_snapshot_id >= x.changed_snapshot_id, false) AS up_to_date,
       -- two that read each other do not wait for each other: they are brought up to date in the same pass
       EXISTS (FROM rd JOIN x y ON y.schema_name = rd.in_schema WHERE rd.schema_name = x.schema_name AND NOT coalesce(y.built_snapshot_id >= y.changed_snapshot_id, false)
               AND NOT EXISTS (FROM rd back WHERE back.schema_name = y.schema_name AND back.in_schema = x.schema_name)) AS reads_out_of_date
FROM x;

-- A built-in alarm, computed when read: a view whose text names a column that a table it reads no longer has
-- (dropped, or renamed), and that was not changed since. From DuckLake's record of columns, the graph and the
-- parser; no data is read. A view that names a column of the same name from another table is listed too.
CREATE VIEW gloss.column_gone AS
WITH gone AS (
  SELECT o.schema_name, o.part, o.object_name, c.column_name, c.end_snapshot AS snapshot_id,
         (SELECT n.column_name FROM __ducklake_metadata_lake.ducklake_column n
          WHERE n.table_id = c.table_id AND n.column_id = c.column_id AND n.begin_snapshot = c.end_snapshot) AS renamed_to
  FROM __ducklake_metadata_lake.ducklake_column c JOIN gloss.object o ON o.object_id = c.table_id
  WHERE c.end_snapshot IS NOT NULL AND c.parent_column IS NULL AND o.live
    AND NOT EXISTS (FROM __ducklake_metadata_lake.ducklake_column l WHERE l.table_id = c.table_id AND l.end_snapshot IS NULL AND l.column_name = c.column_name)),
names AS (
  SELECT o.schema_name, o.part, o.object_name, o.snapshot_id AS view_snapshot_id, list(DISTINCT t.value->'column_names'->>-1) AS names
  FROM gloss.object o JOIN __ducklake_metadata_lake.ducklake_view v ON v.view_id = o.object_id AND v.end_snapshot IS NULL,
       json_tree(json_serialize_sql(v.sql)::JSON) t
  WHERE o.live AND t.type = 'OBJECT' AND t.value->>'type' = 'COLUMN_REF' GROUP BY ALL)
SELECT v.schema_name, v.part, v.object_name, g.schema_name AS in_schema, g.part AS in_part, g.object_name AS in_object,
       g.column_name, g.renamed_to, g.snapshot_id, n.author, n.commit_message AS reason
FROM gone g JOIN gloss.edge e ON (e.in_schema, e.in_part, e.in_object) = (g.schema_name, g.part, g.object_name)
JOIN names v ON (v.schema_name, v.part, v.object_name) = (e.schema_name, e.part, e.object_name)
JOIN __ducklake_metadata_lake.ducklake_snapshot_changes n USING (snapshot_id)
WHERE list_contains(v.names, g.column_name) AND v.view_snapshot_id < g.snapshot_id;

-- What of the model nobody stated yet. For each output and each table an output reads: what one row is,
-- whether it is a fact or a dimension, the kind of a fact. For the columns of an output, which is what people
-- read: a number without a role (nobody said whether it may be summed), and a measure's unit and how it adds
-- up. A text or a date needs no role to be read rightly, so none is asked for.
-- Nothing is wrong where a row stands here: it is what a reader of the output cannot know yet.
CREATE VIEW gloss.not_stated AS
WITH o AS (SELECT DISTINCT in_schema AS schema_name, in_object AS object_name FROM gloss.reads
           WHERE part = '' AND in_part = '' AND schema_name <> 'gloss'),
f AS (SELECT schema_name, object_name, column_name, property, value->>'$' AS said FROM gloss.fact_now WHERE part = ''),
c AS (SELECT n.schema_name, n.object_name, n.column_name,
             regexp_matches(n.column_type, '^(u?(tiny|small|big|huge)?int|integer|double|float|decimal|real|numeric)') AS number,
             (SELECT any_value(said) FROM f WHERE (f.schema_name, f.object_name, f.column_name, f.property) = (n.schema_name, n.object_name, n.column_name, 'role')) AS role
      FROM gloss.column_now n JOIN o USING (schema_name, object_name)
      WHERE n.part = '' AND EXISTS (FROM gloss.object v WHERE v.live AND v.kind = 'view' AND (v.schema_name, v.part, v.object_name) = (n.schema_name, '', n.object_name)))
SELECT o.schema_name, o.object_name, '' AS column_name, p.property FROM o, (SELECT unnest(['grain', 'role']) AS property) p
WHERE NOT EXISTS (FROM f WHERE (f.schema_name, f.object_name, f.column_name, f.property) = (o.schema_name, o.object_name, '', p.property))
UNION ALL
SELECT o.schema_name, o.object_name, '', 'fact_type' FROM o
WHERE EXISTS (FROM f WHERE (f.schema_name, f.object_name, f.column_name, f.property, f.said) = (o.schema_name, o.object_name, '', 'role', 'fact'))
  AND NOT EXISTS (FROM f WHERE (f.schema_name, f.object_name, f.column_name, f.property) = (o.schema_name, o.object_name, '', 'fact_type'))
UNION ALL
SELECT schema_name, object_name, column_name, 'role' FROM c WHERE role IS NULL AND number
UNION ALL
SELECT c.schema_name, c.object_name, c.column_name, p.property FROM c, (SELECT unnest(['unit', 'additivity']) AS property) p
WHERE c.role = 'measure'
  AND NOT EXISTS (FROM f WHERE (f.schema_name, f.object_name, f.column_name, f.property) = (c.schema_name, c.object_name, c.column_name, p.property));

-- A built-in alarm, computed when read: a stated fact whose property is not in the property list (a misspelt
-- name, or one to declare with a row in gloss.property), or whose value is not of a JSON type the list gives it.
CREATE VIEW gloss.fact_shape AS
SELECT f.schema_name, f.part, f.object_name, f.column_name, f.property, f.value, f.author,
       CASE WHEN p.name IS NULL THEN 'not in gloss.property' ELSE 'is ' || json_type(f.value) || ', stated as ' || p.shape END AS problem
FROM gloss.fact_now f LEFT JOIN (SELECT name, arg_max(shape, snapshot_id) AS shape FROM gloss.property GROUP BY 1) p ON p.name = f.property
WHERE p.name IS NULL OR NOT list_contains(string_split(p.shape, '|'), json_type(f.value));

-- Each contract as a document of the Open Data Contract Standard 3.2. Draft while a term is not decided.
CREATE VIEW gloss.odcs AS
WITH said AS (
  SELECT schema_name, object_name, column_name, json_group_object(property, value) AS s, bool_or(basis <> 'decided') AS open
  FROM gloss.term GROUP BY ALL),
typed AS (
  SELECT *, CASE WHEN column_type LIKE '%[]' THEN 'array' WHEN column_type LIKE 'struct%' THEN 'object' WHEN column_type LIKE 'map%' THEN 'map'
                 WHEN column_type LIKE 'bool%' THEN 'boolean' WHEN column_type LIKE 'timestamp%' THEN 'timestamp'
                 WHEN column_type LIKE 'date%' THEN 'date' WHEN column_type LIKE 'time%' THEN 'time'
                 WHEN regexp_matches(column_type, '^(u?(tiny|small|big|huge)?int|integer)') THEN 'integer'
                 WHEN regexp_matches(column_type, '^(double|float|decimal|real|numeric)') THEN 'number' ELSE 'string' END AS logical
  FROM gloss.column_now),
-- The standard takes a pattern on a text, limits as numbers on a number and as texts on a date or time; a unit is no property of its own.
col AS (
  SELECT c.schema_name, c.object_name, list(json_merge_patch('{}', json_object(
           'name', c.column_name, 'physicalType', c.column_type, 'logicalType', c.logical, 'description', s.s->>'description',
           'required', CASE WHEN json_type(s.s->'required') = 'BOOLEAN' THEN (s.s->>'required')::BOOLEAN ELSE false END,
           'primaryKey', CASE WHEN list_contains((t.s->'key')::VARCHAR[], c.column_name) THEN true END,
           'primaryKeyPosition', list_position((t.s->'key')::VARCHAR[], c.column_name),
           'enum', to_json(list_transform(from_json(s.s->'allowed_values', '["JSON"]'),
                                          lambda v: json_merge_patch('{}', json_object('value', v, 'label', s.s->'codes'->>(v->>'$'))))),
           'classification', s.s->>'classification', 'transformLogic', s.s->>'derivation',
           -- what the standard has no place for: the unit and how the column is read
           'customProperties', nullif(to_json(list_filter(list_transform(['unit', 'role', 'additivity', 'empty_means'],
               lambda p: CASE WHEN s.s->>p IS NOT NULL THEN json_object('property', p, 'value', s.s->>p) END), lambda x: x IS NOT NULL))::VARCHAR, '[]')::JSON,
           'logicalTypeOptions', nullif(json_merge_patch('{}', CASE
               WHEN c.logical = 'string' THEN json_object('pattern', s.s->>'pattern')
               WHEN c.logical IN ('integer', 'number') THEN json_object('minimum', TRY_CAST(s.s->>'minimum' AS DOUBLE), 'maximum', TRY_CAST(s.s->>'maximum' AS DOUBLE))
               WHEN c.logical IN ('date', 'timestamp', 'time') THEN json_object('minimum', CASE WHEN json_type(s.s->'minimum') <> 'OBJECT' THEN s.s->>'minimum' END,
                                                                    'maximum', CASE WHEN json_type(s.s->'maximum') <> 'OBJECT' THEN s.s->>'maximum' END)
               ELSE '{}' END)::VARCHAR, '{}')::JSON))
         ORDER BY c.column_order) AS properties, coalesce(bool_or(s.open), false) AS open,
         (SELECT any_value(o.kind) FROM gloss.object o WHERE o.live AND (o.schema_name, o.part, o.object_name) = (c.schema_name, '', c.object_name)) AS kind
  FROM typed c LEFT JOIN said s USING (schema_name, object_name, column_name)
  LEFT JOIN said t ON (t.schema_name, t.object_name, t.column_name) = (c.schema_name, c.object_name, '')
  WHERE c.part = '' GROUP BY ALL),
tbl AS (
  SELECT col.schema_name, list(json_merge_patch('{}', json_object('name', col.object_name, 'physicalType', col.kind, 'logicalType', 'object',
           'dataGranularityDescription', t.s->>'grain', 'properties', col.properties,
           'quality', (SELECT json_group_array(json_merge_patch('{}', json_object('type', 'sql', 'description', k.rule, 'severity', k.severity, 'dimension', k.dimension, 'query', k.sql, 'mustBe', 0)))
                       FROM gloss.check_state k WHERE k.schema_name = col.schema_name AND EXISTS (FROM gloss.reads r
                         WHERE (r.schema_name, r.part, r.object_name, r.in_schema, r.in_part, r.in_object) = (k.schema_name, k.part, k.object_name, col.schema_name, '', col.object_name))))) ORDER BY col.object_name) AS schema,
         bool_or(col.open OR coalesce(t.open, true)) AS open
  FROM col LEFT JOIN said t ON (t.schema_name, t.object_name, t.column_name) = (col.schema_name, col.object_name, '') GROUP BY ALL)
SELECT c.schema_name, json_merge_patch('{}', json_object(
         'apiVersion', 'v3.2.0', 'kind', 'DataContract', 'id', c.schema_name, 'name', c.schema_name, 'version', '1.0.0',
         'status', CASE WHEN c.open OR tbl.open THEN 'draft' ELSE 'active' END,
         'description', json_object('purpose', c.s->>'purpose', 'usage', c.s->>'usage', 'limitations', c.s->>'limitations'),
         'team', json_object('members', json_array(json_object('username', c.s->>'owner', 'role', 'owner'))),
         'slaProperties', c.s->'sla', 'schema', tbl.schema)) AS document
FROM said c LEFT JOIN tbl USING (schema_name) WHERE c.object_name = '';
