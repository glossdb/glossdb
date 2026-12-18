//! Lineage: which columns each column of a view is made from and which decide its rows, and the same from the other end.

mod common;
use common::lake;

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
    assert!(l.read("FROM gloss.column_lineage('c', 'o')").await.is_err());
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
    for (column, from) in [("k", "k"), ("n", "n"), ("v", "v"), ("violations", "v")] {
        assert!(has(column, from), "{column} from {from} in {checked:?}");
    }
    assert!(
        checked.iter().all(|r| r["basis"] != "not read"),
        "{checked:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_column_is_followed_through_every_branch_of_a_wide_union() {
    let l = lake();
    l.source().await;
    let parts = vec!["SELECT k, n FROM s.t"; 100].join(" UNION ALL ");
    l.write(
        "agent:a",
        "a wide view",
        &format!("CREATE SCHEMA c; CREATE VIEW c.wide AS {parts} UNION ALL SELECT n, k FROM s.t"),
    )
    .await
    .unwrap();
    let read = l
        .rows("SELECT column_name, basis, in_object, in_column FROM gloss.column_lineage('c', 'wide') ORDER BY ALL")
        .await;
    let read: Vec<_> = read
        .iter()
        .map(|r| ["column_name", "basis", "in_object", "in_column"].map(|k| r[k].as_str().unwrap()))
        .collect();
    // the last branch gives the columns the other way round
    assert_eq!(
        read,
        [
            ["", "rows", "t", "*"],
            ["k", "value", "t", "k"],
            ["k", "value", "t", "n"],
            ["n", "value", "t", "k"],
            ["n", "value", "t", "n"]
        ]
    );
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
    // the fields of a struct, each from what it was made from
    l.write(
        "agent:a",
        "a struct's star",
        "CREATE VIEW c.p AS SELECT k, s.* FROM (SELECT k, {'a': n, 'b': v} AS s FROM s.t)",
    )
    .await
    .unwrap();
    let o = ends("p").await;
    for end in ["a<value:t.n", "b<value:t.v", "k<value:t.k"] {
        assert!(o.contains(&end.to_string()), "{end} in {o:?}");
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
    // the view, the source's table, and the view that fills it
    let up: Vec<_> = up.iter().map(|r| &r["o"]).collect();
    assert_eq!(up, ["c.u", "s.t", "s.t"]);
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
        // and the rows of both tables
        let both = ["r.d.*", "s.t.*"];
        let mut wanted: Vec<_> = both
            .iter()
            .chain(&rows)
            .map(|source| format!("rows {source}"))
            .collect();
        wanted.sort();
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

#[tokio::test(flavor = "multi_thread")]
async fn a_sort_below_a_limit_and_a_join_on_more_than_equal_keys_decide_the_rows() {
    let l = lake();
    l.source().await;
    l.source_of("r", "d", "full", &["k"], "k,m\n1,x\n2,y\n")
        .await;
    l.write(
        "agent:a",
        "two ways to decide rows",
        "
        CREATE SCHEMA c;
        CREATE VIEW c.sorted AS SELECT k, v FROM s.t ORDER BY v DESC;
        CREATE VIEW c.first AS SELECT k FROM c.sorted LIMIT 1;
        CREATE VIEW c.joined AS SELECT t.k FROM s.t t LEFT JOIN r.d d ON t.k = d.k AND (d.m = 'x' OR t.v > 1)",
    )
    .await
    .unwrap();
    for (view, wanted) in [
        ("first", vec!["t.*", "t.v"]),
        ("joined", vec!["d.*", "d.k", "d.m", "t.*", "t.k", "t.v"]),
    ] {
        let rows = l
            .rows(&format!(
                "SELECT in_object || '.' || in_column AS f FROM gloss.column_lineage('c', '{view}') WHERE basis <> 'value' ORDER BY 1"
            ))
            .await;
        let found: Vec<_> = rows.iter().map(|r| &r["f"]).collect();
        assert_eq!(found, wanted, "{view}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_column_is_followed_through_macros_and_through_a_table_an_output_fills() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "an output through two macros and a table",
        "
        CREATE SCHEMA c; CREATE SCHEMA c._build; CREATE TABLE c.rate AS SELECT 'a' AS n, 2 AS r;
        CREATE VIEW c._build.kept AS SELECT k, n, v FROM s.t;
        COMMENT ON VIEW c._build.kept IS '{\"table\": [\"c\", \"kept\"], \"key\": [\"k\"]}'",
    )
    .await
    .unwrap();
    l.write(
        "agent:a",
        "the output",
        "
        CREATE MACRO c.of(x) AS (SELECT max(r) FROM c.rate WHERE n = x);
        CREATE MACRO c.over(least) AS TABLE SELECT * FROM c.kept WHERE v > least;
        CREATE VIEW c.o AS SELECT k, v * c.of(n) AS total FROM c.over(0)",
    )
    .await
    .unwrap();
    let from = l.rows("SELECT string_agg(f, ', ' ORDER BY f) AS f FROM (SELECT DISTINCT column_name || ' ' || basis || ' ' || in_schema || '.' || in_object || '.' || in_column AS f
                       FROM gloss.column_lineage('c', 'o'))").await;
    assert_eq!(
        from[0]["f"],
        " rows c.rate.*,  rows c.rate.n,  rows s.t.*,  rows s.t.n,  rows s.t.v, k value s.t.k, total value c.rate.r, total value s.t.v"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_count_rests_on_the_rows_of_what_it_counts_and_a_table_named_in_a_string_is_followed() {
    let l = lake();
    l.source().await;
    l.write("agent:a", "a count over a view, and a name in a string", "
        CREATE SCHEMA c; CREATE VIEW c.kept AS SELECT k FROM s.t WHERE v > 0; CREATE VIEW c.n AS SELECT count(*) AS n FROM c.kept;
        CREATE VIEW c.said AS SELECT k FROM query_table('s.t')").await.unwrap();
    let from = l
        .rows("SELECT in_column FROM gloss.column_lineage('c', 'n') WHERE basis = 'rows' ORDER BY ALL")
        .await;
    let from: Vec<_> = from.iter().map(|r| &r["in_column"]).collect();
    assert_eq!(from, ["*", "v"]);
    let counted = l
        .rows("SELECT in_object || '.' || in_column AS f FROM gloss.column_lineage('c', 'n') WHERE column_name = 'n' ORDER BY 1")
        .await;
    let counted: Vec<_> = counted.iter().map(|r| &r["f"]).collect();
    assert_eq!(counted, ["t.*", "t.v"]);
    let rests = l.rows("SELECT basis FROM gloss.column_impact('s', 't', 'v') WHERE object_name = 'n' ORDER BY 1").await;
    let rests: Vec<_> = rests.iter().map(|r| &r["basis"]).collect();
    assert_eq!(rests, ["rows", "value"]);
    let said = l
        .rows("SELECT in_object, in_column FROM gloss.column_lineage('c', 'said') WHERE basis = 'value'")
        .await;
    assert_eq!(
        (said.len(), &said[0]["in_object"], &said[0]["in_column"]),
        (1, &"t".into(), &"k".into())
    );
}
