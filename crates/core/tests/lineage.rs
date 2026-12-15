//! Lineage on request: the server's function inside the engine reads a view's query when it is asked, and
//! nothing of it is stored.

mod common;
use common::lake;

/// Every table and view with its columns, as the function takes them.
const TABLES: &str = "(SELECT json_group_array(json_object('schema_name', schema_name, 'part', part, 'object_name', object_name, 'columns', columns))::VARCHAR
  FROM (SELECT schema_name, part, object_name, list({'name': column_name, 'type': column_type} ORDER BY column_order) AS columns
        FROM gloss.columns GROUP BY ALL))";

#[tokio::test(flavor = "multi_thread")]
async fn a_views_query_is_read_from_sql_column_by_column_with_each_source_by_its_place() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "a contract",
        "CREATE SCHEMA c; CREATE SCHEMA c._build;
         CREATE VIEW c._build.b AS SELECT k, v * 2 AS w FROM s.t WHERE n <> 'x';
         CREATE VIEW c.o AS SELECT k, sum(w) AS total FROM c._build.b GROUP BY ALL",
    )
    .await
    .unwrap();
    // the views' texts are the lake's; the function is called on them as rows
    let read = format!(
        "WITH a AS (SELECT o.part, o.object_name, gloss_lineage(v.sql, {TABLES})::JSON AS a
                    FROM gloss.objects o JOIN __ducklake_metadata_lake.ducklake_view v ON v.view_id = o.object_id AND v.end_snapshot IS NULL
                    WHERE o.schema_name = 'c')
         SELECT a.part, a.object_name, c->>'name' AS column_name, c->>'made_by' AS made_by, f->>'schema_name' AS schema_name, f->>'part' AS in_part,
                f->>'object_name' AS in_object, f->>'column_name' AS in_column
         FROM a, unnest(from_json(a.a->'columns', '[\"JSON\"]')) AS x(c), unnest(from_json(c->'from', '[\"JSON\"]')) AS y(f)
         ORDER BY ALL"
    );
    let rows = l.rows(&read).await;
    let of = |object: &str, column: &str| {
        rows.iter()
            .find(|r| r["object_name"] == object && r["column_name"] == column)
            .unwrap_or_else(|| panic!("{object}.{column} in {rows:?}"))
    };
    let total = of("o", "total");
    assert_eq!(
        (
            &total["schema_name"],
            &total["in_part"],
            &total["in_object"],
            &total["in_column"]
        ),
        (&"c".into(), &"_build".into(), &"b".into(), &"w".into())
    );
    assert_eq!(total["made_by"], "aggregation");
    let w = of("b", "w");
    assert_eq!(
        (
            &w["schema_name"],
            &w["in_part"],
            &w["in_object"],
            &w["in_column"]
        ),
        (&"s".into(), &"".into(), &"t".into(), &"v".into())
    );
    // the columns that decide the rows are apart from those a value comes from
    let decide = l
        .rows(&format!(
            "SELECT r->>'object_name' AS in_object, r->>'column_name' AS in_column, r->>'used_in' AS used_in
             FROM (SELECT gloss_lineage(v.sql, {TABLES})::JSON AS a FROM __ducklake_metadata_lake.ducklake_view v WHERE v.view_name = 'b' AND v.end_snapshot IS NULL),
                  unnest(from_json(a->'rows', '[\"JSON\"]')) AS x(r)"
        ))
        .await;
    assert_eq!(decide.len(), 1);
    assert_eq!(decide[0]["in_column"], "n");
    assert_eq!(decide[0]["used_in"], "filter");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_function_answers_null_an_error_and_many_rows_at_once_without_ending_the_process() {
    let l = lake();
    // NULL in, NULL out; a query that cannot be read is an answer, not a failed statement
    let edge = l
        .rows("SELECT gloss_lineage(NULL, '[]') IS NULL AS none, gloss_lineage('SELECT (', '[]')::JSON->>'error' IS NOT NULL AS said")
        .await;
    assert_eq!(edge[0]["none"], true);
    assert_eq!(edge[0]["said"], true);
    // many rows, handed over by several of the engine's threads
    let many = l
        .rows("SELECT count(*) AS n, count(DISTINCT a->'columns'->0->>'name') AS names
               FROM (SELECT gloss_lineage('SELECT ' || i || ' AS c' || i, '[]')::JSON AS a FROM range(5000) t(i))")
        .await;
    assert_eq!(many[0]["n"], 5000);
    assert_eq!(many[0]["names"], 5000);
    // a chain that ended the process on the engine's own thread
    let chain = vec!["SELECT 1 AS a"; 150].join(" UNION ALL ");
    let deep = l
        .rows(&format!(
            "SELECT json_array_length(gloss_lineage('{chain}', '[]')::JSON->'columns') AS columns"
        ))
        .await;
    assert_eq!(deep[0]["columns"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_view_is_read_whole_from_the_text_the_lake_keeps_of_it() {
    let l = lake();
    l.source().await;
    // DuckLake keeps a join in brackets and a named value list inside a query of its own
    l.write(
        "agent:a",
        "a contract",
        "CREATE SCHEMA c;
         CREATE VIEW c.m AS SELECT * FROM (VALUES (1, 'x', 'y')) AS v(k, a, b);
         CREATE VIEW c.j AS WITH y AS (SELECT * FROM s.t) SELECT y.*, m.a, o.b AS again
           FROM y LEFT JOIN c.m AS m ON m.k = y.k LEFT JOIN c.m AS o ON o.k = m.k",
    )
    .await
    .unwrap();
    let rows = l
        .rows(&format!(
            "SELECT o.object_name, v.sql LIKE '%(%JOIN%' OR v.sql LIKE '%valueslist%' AS rewritten,
                    list_transform(from_json(gloss_lineage(v.sql, {TABLES})::JSON->'columns', '[{{\"name\":\"VARCHAR\"}}]'), lambda c: c.name) AS read,
                    (SELECT list(column_name ORDER BY column_order) FROM gloss.columns c WHERE (c.schema_name, c.object_name) = (o.schema_name, o.object_name)) AS engine
             FROM gloss.objects o JOIN __ducklake_metadata_lake.ducklake_view v ON v.view_id = o.object_id AND v.end_snapshot IS NULL
             WHERE o.schema_name = 'c' ORDER BY ALL"
        ))
        .await;
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert_eq!(row["rewritten"], true, "{row:?}");
        assert_eq!(row["read"], row["engine"], "{row:?}");
    }
    assert_eq!(rows[0]["read"].as_array().unwrap().len(), 5);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_output_is_traced_to_table_columns_and_a_table_column_to_what_rests_on_it() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "a contract",
        "CREATE SCHEMA c; CREATE SCHEMA c._build;
         CREATE VIEW c._build.b AS SELECT k, v * 2 AS w FROM s.t WHERE n <> 'x';
         CREATE VIEW c.o AS SELECT k, sum(w) AS total FROM c._build.b GROUP BY ALL",
    )
    .await
    .unwrap();
    // nothing of it is stored: the reads work it out
    let from = l
        .rows("SELECT column_name, basis, in_schema || '.' || in_object || '.' || in_column AS source, distance FROM gloss.column_lineage('c', 'o') ORDER BY ALL")
        .await;
    let has = |column: &str, basis: &str, source: &str, distance: i64| {
        assert!(
            from.iter().any(|r| r["column_name"] == column
                && r["basis"] == basis
                && r["source"] == source
                && r["distance"] == distance),
            "{column} {basis} {source} {distance} in {from:?}"
        );
    };
    has("total", "value", "s.t.v", 2);
    has("k", "value", "s.t.k", 2);
    // the filter of the view below and the group of the output decide the rows
    has("", "rows", "s.t.n", 2);
    has("", "rows", "s.t.k", 2);
    assert!(
        !from
            .iter()
            .any(|r| r["column_name"] == "total" && r["source"] == "s.t.n")
    );

    // from the other end: what rests on a column of the table
    let on = |column: &'static str| {
        let l = &l;
        async move {
            l.rows(&format!(
                "SELECT schema_name || '.' || part || '.' || object_name || '.' || column_name AS place, basis FROM gloss.column_impact('s', 't', '{column}') ORDER BY ALL"
            ))
            .await
            .iter()
            .map(|r| format!("{} {}", r["place"].as_str().unwrap(), r["basis"].as_str().unwrap()))
            .collect::<Vec<_>>()
        }
    };
    // the server's own row view of the table is among them
    assert_eq!(
        on("v").await,
        [
            "c..o.total value",
            "c._build.b.w value",
            "s._rows.t.v value"
        ]
    );
    // a column that only decides rows: the views depend on it by their rows, not by a column
    assert_eq!(
        on("n").await,
        ["c..o. rows", "c._build.b. rows", "s._rows.t.n value"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renamed_view_is_traced_under_its_new_name_and_the_servers_row_view_like_any_view() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "an output over a step",
        "CREATE SCHEMA c; CREATE SCHEMA c._build;
         CREATE VIEW c._build.step AS SELECT k, v * 2 AS double FROM s.t WHERE n <> 'x';
         CREATE VIEW c.o AS SELECT b.k, b.double, t.n FROM c._build.step b JOIN lake.s.t t ON t.k = b.k",
    )
    .await
    .unwrap();
    let double = |view: &'static str| {
        let l = &l;
        async move {
            l.rows(&format!(
                "SELECT in_schema || '.' || in_object || '.' || in_column AS source FROM gloss.column_lineage('c', '{view}') WHERE (column_name, basis) = ('double', 'value')"
            ))
            .await
        }
    };
    assert_eq!(double("o").await[0]["source"], "s.t.v");
    // a renamed view is read under its new name: there is nothing to carry along
    l.write("agent:a", "a better name", "ALTER VIEW c.o RENAME TO out")
        .await
        .unwrap();
    assert_eq!(double("out").await[0]["source"], "s.t.v");
    assert!(double("o").await.is_empty());
    // a row view the server writes is read like a caller's view
    l.write(
        "agent:a",
        "a filter",
        "COMMENT ON COLUMN s.t.v IS '{\"required\": true}'",
    )
    .await
    .unwrap();
    let checked = l
        .rows("SELECT column_name, basis, in_object, coalesce(in_column, '') AS in_column FROM gloss.column_lineage('s', 't', of_part := '_rows')")
        .await;
    let has = |column: &str, from: &str| {
        checked.iter().any(|r| {
            r["column_name"] == column
                && r["basis"] == "value"
                && r["in_object"] == "t"
                && r["in_column"] == from
        })
    };
    // each column of the table, and the filter's own from the column it is stated on; nothing is left unread
    for (column, from) in [("k", "k"), ("n", "n"), ("v", "v"), ("breaks", "v")] {
        assert!(has(column, from), "{column} from {from} in {checked:?}");
    }
    assert!(
        checked.iter().all(|r| r["basis"] != "not read"),
        "{checked:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lineage_that_is_not_whole_says_so() {
    let l = lake();
    l.source().await;
    // polyglot follows a column through 64 nested parts and no further: from 65 parts of UNION ALL on it names
    // a part of the query as the source. The read never answers with less and no word about it
    let parts = vec!["SELECT k, n FROM s.t"; 65].join(" UNION ALL ");
    l.write(
        "agent:a",
        "a wide view",
        &format!("CREATE SCHEMA c; CREATE VIEW c.wide AS {parts}"),
    )
    .await
    .unwrap();
    let read = l
        .rows("SELECT column_name, basis, in_object FROM gloss.column_lineage('c', 'wide') ORDER BY ALL")
        .await;
    for column in ["k", "n"] {
        let of: Vec<_> = read.iter().filter(|r| r["column_name"] == column).collect();
        let whole = of
            .iter()
            .any(|r| r["basis"] == "value" && r["in_object"] == "t");
        let said = of.iter().any(|r| r["basis"] == "not read");
        assert!(whole || said, "{column} in {read:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_column_ends_at_a_table_or_at_the_view_that_makes_it_and_a_whole_row_is_every_column() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "constants, a view on them, a whole row",
        "CREATE SCHEMA c; \
         CREATE VIEW c.rate AS SELECT * FROM (VALUES (1, 2.5), (2, 4.0)) AS r(k, factor); \
         CREATE VIEW c.o AS SELECT t.k, t.n || r.factor AS scaled FROM s.t JOIN c.rate r ON r.k = t.k; \
         CREATE VIEW c.h AS SELECT k, hash(t) AS row_hash, t.snapshot_id AS written_in FROM s.t",
    )
    .await
    .unwrap();
    let ends = |view: &'static str| {
        let l = &l;
        async move {
            let rows = l
                .rows(&format!(
                    "SELECT column_name || '<' || basis || ':' || in_object || '.' || coalesce(in_column, '') AS e \
                     FROM gloss.column_lineage('c', '{view}') ORDER BY 1"
                ))
                .await;
            rows.iter()
                .map(|r| r["e"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        }
    };
    // constants: the column ends at the view that holds them, and nothing says "not read"
    assert_eq!(ends("rate").await, ["factor<value:rate.", "k<value:rate."]);
    let o = ends("o").await;
    // through the view of constants to its end, beside the table's column
    for end in [
        "scaled<value:t.n",
        "scaled<value:rate.",
        "<rows:t.k",
        "<rows:rate.",
    ] {
        assert!(o.contains(&end.to_string()), "{end} in {o:?}");
    }
    // the table's row: each of its columns
    let o = ends("h").await;
    let columns = l
        .rows("SELECT column_name FROM gloss.columns WHERE (schema_name, part, object_name) = ('s', '', 't')")
        .await;
    for column in &columns {
        let end = format!(
            "row_hash<value:t.{}",
            column["column_name"].as_str().unwrap()
        );
        assert!(o.contains(&end), "{end} in {o:?}");
    }
    // a row's own value that is no column stays what it is, and is not every column
    let written: Vec<_> = o.iter().filter(|e| e.starts_with("written_in<")).collect();
    assert_eq!(written, ["written_in<value:t.snapshot_id"], "{o:?}");
    // a column whose sources the reading does not list says so, and is never silently without a source
    l.write(
        "agent:a",
        "a struct's star",
        "CREATE VIEW c.p AS SELECT k, s.* FROM (SELECT k, {'a': n, 'b': v} AS s FROM s.t)",
    )
    .await
    .unwrap();
    let p = l
        .rows("SELECT column_name, basis FROM gloss.column_lineage('c', 'p') ORDER BY ALL")
        .await;
    for column in ["a", "b"] {
        assert!(
            p.iter()
                .any(|r| r["column_name"] == column && r["basis"] == "not read"),
            "{column} in {p:?}"
        );
    }
    // what rests on a constant is asked as of any column
    let rests = l.rows("SELECT object_name, column_name, basis FROM gloss.column_impact('c', 'rate', 'factor') ORDER BY ALL").await;
    assert!(
        rests.iter().any(|r| r["object_name"] == "o"
            && r["column_name"] == "scaled"
            && r["basis"] == "value"),
        "{rests:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_view_in_a_part_of_a_schema_has_its_columns_under_its_schema_and_part() {
    let l = lake();
    l.source().await;
    // the engine names a part of a schema by the part alone; two schemas with a view of one name in the same part
    l.write(
        "agent:a",
        "two contracts, each with a step of the same name",
        "CREATE SCHEMA c; CREATE SCHEMA c._build; CREATE VIEW c._build.step AS SELECT k, v FROM s.t;
         CREATE SCHEMA d; CREATE SCHEMA d._build; CREATE VIEW d._build.step AS SELECT n FROM s.t;
         CREATE VIEW c.o AS SELECT * FROM c._build.step",
    )
    .await
    .unwrap();
    let columns = l
        .rows("SELECT schema_name || '.' || part || '.' || object_name AS view, list(column_name ORDER BY column_order)::VARCHAR AS columns FROM gloss.columns WHERE kind = 'view' AND object_name IN ('step', 'o') GROUP BY ALL ORDER BY 1")
        .await;
    let got: Vec<(&str, &str)> = columns
        .iter()
        .map(|r| (r["view"].as_str().unwrap(), r["columns"].as_str().unwrap()))
        .collect();
    assert_eq!(
        got,
        [
            ("c..o", "[k, v]"),
            ("c._build.step", "[k, v]"),
            ("d._build.step", "[n]")
        ]
    );
    // so a star over a view in a part is followed to the table
    let lineage = l
        .rows("SELECT column_name, in_object || '.' || in_column AS source FROM gloss.column_lineage('c', 'o') WHERE basis = 'value' ORDER BY 1")
        .await;
    assert_eq!(lineage.len(), 2, "{lineage:?}");
    assert_eq!(lineage[1]["source"], "t.v");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_written_in_another_case_is_the_table_the_engine_finds() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "names in capitals",
        "CREATE SCHEMA c; CREATE VIEW c.u AS SELECT K, N FROM S.T; CREATE VIEW c.above AS SELECT K FROM C.U",
    )
    .await
    .unwrap();
    let up = l
        .rows("SELECT schema_name || '.' || object_name AS o FROM gloss.upstream('c', 'above') ORDER BY distance")
        .await;
    assert_eq!(up.len(), 2, "{up:?}");
    assert_eq!(up[0]["o"], "c.u");
    assert_eq!(up[1]["o"], "s.t");
    let down = l
        .rows("SELECT object_name FROM gloss.downstream('s', 't') ORDER BY ALL")
        .await;
    assert!(down.iter().any(|r| r["object_name"] == "above"), "{down:?}");
    let from = l
        .rows("SELECT column_name, in_object, in_column FROM gloss.column_lineage('c', 'above') WHERE basis = 'value'")
        .await;
    assert!(
        from.iter()
            .any(|r| r["in_object"] == "t" && r["in_column"] == "k"),
        "{from:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_column_read_from_a_file_ends_at_the_build_view_that_reads_the_file() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "an output over a build view",
        "CREATE SCHEMA c; CREATE VIEW c.o AS SELECT k, v * 2 AS w FROM s._build.t WHERE n <> ''",
    )
    .await
    .unwrap();
    let ends = l
        .rows("SELECT column_name, basis, in_schema, in_part, in_object, in_column, distance FROM gloss.column_lineage('c', 'o') ORDER BY ALL")
        .await;
    // the two values, and the filter's column that decides the rows: each ends at the build view
    assert_eq!(ends.len(), 3, "{ends:?}");
    for (row, (column, basis)) in ends
        .iter()
        .zip([("", "rows"), ("k", "value"), ("w", "value")])
    {
        assert_eq!(row["column_name"], column);
        assert_eq!(row["basis"], basis);
        assert_eq!(row["in_part"], "_build");
        assert_eq!(row["in_object"], "t");
        assert!(row["in_column"].is_null());
    }
    // and from the build view's column up: what is made from it, and whose rows it decides
    let rests = l
        .rows("SELECT object_name, column_name, basis FROM gloss.column_impact('s', 't', 'n', of_part := '_build') WHERE schema_name = 'c'")
        .await;
    assert_eq!(rests.len(), 1, "{rests:?}");
    assert_eq!(rests[0]["basis"], "rows");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_joins_and_filters_of_each_branch_of_a_stored_union_are_read() {
    let l = lake();
    l.source().await;
    l.source_of("r", "d", "full", &["k"], "k,m\n1,x\n2,y\n")
        .await;
    // the lake keeps a view as the engine prints it: each branch in brackets, a join in brackets, a set
    // operation in FROM with a name or without, a lateral subquery without its word. What decides the rows
    // is read in every branch, by the tables behind the aliases
    l.write(
        "agent:a",
        "two queries under one another",
        "CREATE SCHEMA c; \
         CREATE VIEW c.w AS \
           SELECT x.k, x.n, y.m FROM s.t AS x LEFT JOIN r.d AS y ON x.k = y.k WHERE x.v > 0 \
           UNION ALL \
           SELECT z.k, z.n, e.m FROM s.t AS z JOIN r.d AS e USING (k) WHERE z.n <> 'a'; \
         CREATE VIEW c.g AS SELECT n, count(*) AS rows_in FROM (SELECT n FROM s.t WHERE v > 0 UNION ALL SELECT m FROM r.d WHERE k > 1) GROUP BY n; \
         CREATE VIEW c.l AS SELECT x.k, y.m FROM s.t AS x, LATERAL (SELECT m FROM r.d AS d WHERE d.k = x.k) AS y WHERE x.v > 0; \
         CREATE VIEW c.n AS SELECT * FROM (SELECT k, n FROM s.t WHERE v = 1 UNION ALL SELECT k, m FROM r.d) AS u WHERE u.k > 2 \
           UNION ALL SELECT k, m FROM r.d WHERE k > 0",
    )
    .await
    .unwrap();
    for (view, rows) in [
        ("w", vec!["r.d.k", "s.t.k", "s.t.n", "s.t.v"]),
        ("g", vec!["r.d.k", "r.d.m", "s.t.n", "s.t.v"]),
        ("l", vec!["r.d.k", "s.t.k", "s.t.v"]),
        ("n", vec!["r.d.k", "s.t.k", "s.t.v"]),
    ] {
        let read = l
            .rows(&format!(
                "SELECT DISTINCT basis, coalesce(in_schema || '.' || in_object || '.' || in_column, '') AS source \
                 FROM gloss.column_lineage('c', '{view}') WHERE basis IN ('rows', 'not read') ORDER BY ALL"
            ))
            .await;
        let found: Vec<_> = read
            .iter()
            .map(|r| {
                format!(
                    "{} {}",
                    r["basis"].as_str().unwrap(),
                    r["source"].as_str().unwrap()
                )
            })
            .collect();
        let wanted: Vec<_> = rows.iter().map(|source| format!("rows {source}")).collect();
        assert_eq!(found, wanted, "{view}");
    }
    // and so a change to a column a branch filters on reaches the view
    let rests = l
        .rows("SELECT DISTINCT object_name FROM gloss.column_impact('s', 't', 'v') WHERE schema_name = 'c' ORDER BY ALL")
        .await;
    assert_eq!(rests.len(), 4, "{rests:?}");
    // the star over a named set operation is its columns: each has its sources
    let values = l
        .rows("SELECT DISTINCT column_name FROM gloss.column_lineage('c', 'n') WHERE basis = 'value' ORDER BY ALL")
        .await;
    assert_eq!(values.len(), 2, "{values:?}");
}
