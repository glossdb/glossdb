//! Lineage on request: the server's function inside the engine reads a view's query when it is asked, and
//! nothing of it is stored.

mod common;
use common::lake;

/// Every table and view with its columns, as the function takes them.
const TABLES: &str = "(SELECT json_group_array(json_object('schema_name', schema_name, 'part', part, 'object_name', object_name, 'columns', columns))::VARCHAR
  FROM (SELECT schema_name, part, object_name, list({'name': column_name, 'type': column_type} ORDER BY column_order) AS columns
        FROM gloss.column GROUP BY ALL))";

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
                    FROM gloss.object o JOIN __ducklake_metadata_lake.ducklake_view v ON v.view_id = o.object_id AND v.end_snapshot IS NULL
                    WHERE o.live AND o.schema_name = 'c')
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
                    (SELECT list(column_name ORDER BY column_order) FROM gloss.column c WHERE (c.schema_name, c.object_name) = (o.schema_name, o.object_name)) AS engine
             FROM gloss.object o JOIN __ducklake_metadata_lake.ducklake_view v ON v.view_id = o.object_id AND v.end_snapshot IS NULL
             WHERE o.live AND o.schema_name = 'c' ORDER BY ALL"
        ))
        .await;
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert_eq!(row["rewritten"], true, "{row:?}");
        assert_eq!(row["read"], row["engine"], "{row:?}");
    }
    assert_eq!(rows[0]["read"].as_array().unwrap().len(), 5);
}
