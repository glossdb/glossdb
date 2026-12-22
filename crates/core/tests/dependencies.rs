//! A table that a view reads by a string (`query_table`, `query`) is a dependency like one its text names: the
//! engine's plan of the view gives it.

mod common;
use common::{Scratch, lake, limits};

async fn put(l: &Scratch, sql: &str) -> glossdb_core::Answer {
    let a = l.write("agent:a", "a dependency", sql).await.unwrap();
    assert!(a.failed_after_call.is_empty(), "{a:?}");
    a
}

#[tokio::test]
async fn a_table_read_by_a_string_is_a_dependency_for_checks_the_graph_and_the_lineage() {
    let l = lake();
    put(
        &l,
        "CREATE SCHEMA s; CREATE SCHEMA c; CREATE SCHEMA c._checks;
        CREATE TABLE s.t(i INT); CREATE TABLE s.u(i INT);
        CREATE VIEW c.v AS SELECT i FROM query_table('s.' || 't');
        CREATE VIEW c.w AS SELECT i AS k FROM c.v;
        CREATE VIEW c._checks.bad AS FROM c.w;
        CREATE VIEW c._checks.other AS FROM s.u",
    )
    .await;
    // rows in the table: the check above it runs, and no other
    let answer = put(&l, "INSERT INTO s.t VALUES(1)").await;
    let checks = answer.state_after_call.checks;
    assert_eq!(checks.len(), 1, "{checks:?}");
    assert_eq!(checks[0]["check"], "c._checks.bad");
    assert_eq!(checks[0]["rows_found"], 1);
    for q in [
        "SELECT distance FROM gloss.column_lineage('c','w') WHERE in_object='t' AND in_column='i' AND column_name='k'",
        "SELECT distance FROM gloss.column_impact('s','t','i') WHERE object_name='w' AND column_name='k'",
        "SELECT distance FROM gloss.upstream('c','w') WHERE object_name='t'",
        "SELECT distance FROM gloss.downstream('s','t') WHERE object_name='w'",
    ] {
        let rows = l.rows(q).await;
        assert_eq!(rows.len(), 1, "{q}");
        assert_eq!(rows[0]["distance"], 2, "{q}");
    }
    let schema = l
        .rows("SELECT terms FROM gloss.contract('c') WHERE object_name=''")
        .await;
    assert_eq!(
        schema[0]["terms"]["upstream"]["value"],
        serde_json::json!(["s"])
    );
}

#[tokio::test]
async fn a_table_built_from_a_table_read_by_a_string_is_loaded_after_it() {
    let l = lake();
    put(
        &l,
        r#"CREATE SCHEMA s; CREATE SCHEMA o; CREATE SCHEMA o._build;
        CREATE TABLE s.t(i INT); INSERT INTO s.t VALUES(1);
        CREATE VIEW o._build.z AS FROM query_table('s.t');
        COMMENT ON VIEW o._build.z IS '{"table":["o","z"]}'"#,
    )
    .await;
    // by its name it would be loaded first
    put(
        &l,
        r#"CREATE VIEW o._build.a AS FROM query('FROM o.z');
        COMMENT ON VIEW o._build.a IS '{"table":["o","a"]}'"#,
    )
    .await;
    put(&l, "INSERT INTO s.t VALUES(2)").await;
    assert_eq!(l.rows("FROM o.z").await.len(), 2);
    assert_eq!(l.rows("FROM o.a").await.len(), 2);
}

#[tokio::test]
async fn a_table_read_through_macros_is_as_far_as_the_macros_between() {
    let l = lake();
    put(
        &l,
        "CREATE SCHEMA s; CREATE TABLE s.t(i INT);
        CREATE MACRO s.m() AS TABLE FROM s.t;
        CREATE MACRO s.n() AS TABLE FROM s.m();
        CREATE VIEW s.v AS FROM s.n()",
    )
    .await;
    // the plan scans the table directly: that adds no shorter way
    let u = l
        .rows("SELECT distance FROM gloss.upstream('s','v') WHERE object_name='t'")
        .await;
    assert_eq!(u[0]["distance"], 3);
    let c = l
        .rows("SELECT distance FROM gloss.column_lineage('s','v') WHERE in_column='i'")
        .await;
    assert_eq!(c[0]["distance"], 1);
}

#[tokio::test]
async fn a_replaced_view_depends_on_what_it_reads_now_also_after_a_restart() {
    let mut l = lake();
    put(
        &l,
        "CREATE SCHEMA s; CREATE TABLE s.t(i INT); CREATE TABLE s.u(i INT);
        CREATE VIEW s.v AS FROM query_table('s.' || 't')",
    )
    .await;
    put(
        &l,
        "CREATE OR REPLACE VIEW s.v AS FROM query_table('s.' || 'u')",
    )
    .await;
    let model = "FROM gloss.upstream('s','v') ORDER BY ALL;
                 FROM gloss.column_lineage('s','v') ORDER BY ALL;
                 FROM gloss.column_impact('s','u','i') ORDER BY ALL";
    let updated = l.read(model).await.unwrap();
    assert_eq!(updated[0].len(), 1);
    assert_eq!(updated[0][0]["object_name"], "u");
    let start = glossdb_engine::start::workspace(l.dir.path());
    drop(l.lake);
    l.lake = glossdb_core::Lake::open(&start, limits(120)).unwrap();
    assert_eq!(l.read(model).await.unwrap(), updated);
}

#[tokio::test]
async fn a_view_whose_table_is_dropped_is_read_again_when_the_table_is_back() {
    let l = lake();
    put(
        &l,
        "CREATE SCHEMA s; CREATE TABLE s.t(i INT); CREATE VIEW s.v AS FROM query_table('s.' || 't')",
    )
    .await;
    let dropped = put(&l, "DROP TABLE s.t").await;
    assert_eq!(dropped.state_after_call.views_broken.len(), 1);
    let basis = "SELECT basis FROM gloss.column_lineage('s','v')";
    assert_eq!(l.rows(basis).await[0]["basis"], "not read");
    let back = put(&l, "CREATE TABLE s.t(i INT)").await;
    assert!(back.state_after_call.views_broken.is_empty());
    assert_eq!(l.rows(basis).await[0]["basis"], "rows");
}

#[tokio::test]
async fn a_view_over_a_file_and_a_cte_ends_at_the_view() {
    let l = lake();
    let file = l.file("file.csv", "i\n1\n");
    put(
        &l,
        &format!(
            "CREATE SCHEMA s; CREATE VIEW s.v AS WITH local_data AS (FROM '{file}') FROM local_data"
        ),
    )
    .await;
    let lineage = l.rows("FROM gloss.column_lineage('s','v')").await;
    assert_eq!(lineage.len(), 1);
    assert_eq!(lineage[0]["basis"], "value", "{lineage:?}");
    assert!(lineage[0]["in_column"].is_null());
}
