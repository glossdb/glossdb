//! The object graph and the column mappings of a bound query must agree, even for a name in a string.

mod common;
use common::{Scratch, lake, limits};

async fn put(l: &Scratch, sql: &str) -> glossdb_core::Answer {
    let a = l.write("agent:test", "dependency test", sql).await.unwrap();
    assert!(a.failed_after_call.is_empty(), "{a:?}");
    a
}

#[tokio::test]
async fn snapshot_read_sees_a_new_row_even_with_an_indirect_reference() {
    let l = lake();
    put(
        &l,
        "CREATE SCHEMA s; CREATE SCHEMA s._checks; CREATE TABLE s.t(i INT);
            CREATE VIEW s._checks.bad AS FROM query_table('s.t')",
    )
    .await;
    let check = "SELECT rows_found, snapshot_id FROM gloss.checks('s')";
    let first = l.rows(check).await;
    assert_eq!(first[0]["rows_found"], 0);
    put(&l, "INSERT INTO s.t VALUES (1)").await;
    let next = l.rows(check).await;
    assert_eq!(next[0]["rows_found"], 1);
    assert_ne!(first[0]["snapshot_id"], next[0]["snapshot_id"]);
    assert_eq!(
        l.rows("SELECT result FROM gloss.contract('s') WHERE part='_checks'")
            .await[0]["result"]["rows_found"],
        1
    );
}

#[tokio::test]
async fn write_response_includes_affected_check_but_no_unrelated_check() {
    let l = lake();
    put(
        &l,
        "CREATE SCHEMA s; CREATE SCHEMA c; CREATE SCHEMA c._checks;
            CREATE TABLE s.t(i INT); CREATE TABLE s.u(i INT);
            CREATE VIEW c._checks.bad AS FROM query_table('s.t');
            CREATE VIEW c._checks.other AS FROM s.u",
    )
    .await;
    let a = put(&l, "INSERT INTO s.t VALUES(1)").await;
    assert_eq!(a.state_after_call.checks.len(), 1, "{a:?}");
    assert_eq!(a.state_after_call.checks[0]["check"], "c._checks.bad");
    assert_eq!(a.state_after_call.checks[0]["rows_found"], 1);
}

#[tokio::test]
async fn both_object_and_column_directions_follow_the_same_two_hops() {
    let l = lake();
    put(
        &l,
        "CREATE SCHEMA s; CREATE SCHEMA c; CREATE TABLE s.t(i INT);
        CREATE VIEW c.v AS SELECT i FROM query_table('s.t');
        CREATE VIEW c.w AS SELECT i AS k FROM c.v",
    )
    .await;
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
async fn query_string_row_dependency_is_enough_to_rebuild() {
    let l = lake();
    put(
        &l,
        r#"CREATE SCHEMA s; CREATE SCHEMA o; CREATE SCHEMA o._build; CREATE TABLE s.t(i INT);
       CREATE VIEW o._build.n AS SELECT count(*) AS n FROM query('SELECT * FROM s.t');
       COMMENT ON VIEW o._build.n IS '{"table":["o","n"]}'"#,
    )
    .await;
    assert_eq!(l.rows("FROM o.n").await[0]["n"], 0);
    put(&l, "INSERT INTO s.t VALUES (2)").await;
    assert_eq!(l.rows("FROM o.n").await[0]["n"], 1);
}

#[tokio::test]
async fn indirect_build_precedes_its_alphabetically_earlier_consumer() {
    let l = lake();
    put(
        &l,
        r#"CREATE SCHEMA s; CREATE SCHEMA o; CREATE SCHEMA o._build;
        CREATE TABLE s.t(i INT); INSERT INTO s.t VALUES(1);
        CREATE VIEW o._build.z AS FROM query_table('s.t');
        COMMENT ON VIEW o._build.z IS '{"table":["o","z"]}'"#,
    )
    .await;
    put(
        &l,
        r#"CREATE VIEW o._build.a AS FROM query_table('o.z');
        COMMENT ON VIEW o._build.a IS '{"table":["o","a"]}'"#,
    )
    .await;
    put(&l, "INSERT INTO s.t VALUES(2)").await;
    assert_eq!(l.rows("FROM o.z").await.len(), 2);
    assert_eq!(l.rows("FROM o.a").await.len(), 2);
    let affected = l
        .rows(
            "FROM gloss.column_impact('s','t','i')
                           WHERE object_name='a' AND part='' AND column_name='i'",
        )
        .await;
    assert_eq!(affected.len(), 1);
}

#[tokio::test]
async fn expanded_scans_do_not_shorten_macro_paths() {
    let l = lake();
    put(
        &l,
        "CREATE SCHEMA s; CREATE TABLE s.t(i INT);
      CREATE MACRO s.m() AS TABLE FROM s.t;
      CREATE MACRO s.n() AS TABLE FROM s.m();
      CREATE VIEW s.v AS FROM s.n()",
    )
    .await;
    let u = l
        .rows("SELECT distance FROM gloss.upstream('s','v') WHERE object_name='t'")
        .await;
    assert_eq!(u[0]["distance"], 3);
    let c = l
        .rows("SELECT distance FROM gloss.column_lineage('s','v') WHERE in_column='i'")
        .await;
    assert_eq!(c[0]["distance"], 1);
    put(&l, "CREATE VIEW s.indirect AS FROM query_table('s.t')").await;
    // Check the published model independently of how a scan was discovered.
    let missing = l
        .rows(
            "WITH RECURSIVE path(thing, needs) AS (
        SELECT thing, needs FROM gloss_model.edge WHERE relationship='reads'
        UNION SELECT p.thing, e.needs FROM path p JOIN gloss_model.edge e ON p.needs=e.thing
        WHERE e.relationship='reads')
        SELECT thing, needs FROM gloss_model.column_edge WHERE thing <> needs
        EXCEPT FROM path",
        )
        .await;
    assert!(missing.is_empty(), "{missing:?}");
}

#[tokio::test]
async fn replacing_a_definition_removes_old_paths_even_after_restart() {
    let mut l = lake();
    put(
        &l,
        "CREATE SCHEMA s; CREATE TABLE s.t(i INT); CREATE TABLE s.u(i INT);
            CREATE VIEW s.v AS FROM query_table('s.t')",
    )
    .await;
    put(&l, "CREATE OR REPLACE VIEW s.v AS FROM query_table('s.u')").await;
    let q = "SELECT object_name FROM gloss.upstream('s','v')";
    let model = "SELECT * FROM gloss_model.edge ORDER BY ALL;
                 SELECT * FROM gloss_model.column_edge ORDER BY ALL;
                 SELECT * FROM gloss_model.column ORDER BY ALL";
    let incremental = l.read(model).await.unwrap();
    let before = l.rows(q).await;
    assert_eq!(before.len(), 1);
    assert_eq!(before[0]["object_name"], "u");
    let start = glossdb_engine::start::workspace(l.dir.path());
    drop(l.lake);
    l.lake = glossdb_core::Lake::open(&start, limits(120)).unwrap();
    assert_eq!(l.rows(q).await, before);
    assert_eq!(l.read(model).await.unwrap(), incremental);
}

#[tokio::test]
async fn rebind_after_drop_reopen_and_recreate() {
    let mut l = lake();
    put(
        &l,
        "CREATE SCHEMA s; CREATE TABLE s.t(i INT);
            CREATE VIEW s.v AS FROM query_table('s.t'); CREATE VIEW s.w AS FROM s.v",
    )
    .await;
    put(&l, "DROP TABLE s.t").await;
    let start = glossdb_engine::start::workspace(l.dir.path());
    drop(l.lake);
    l.lake = glossdb_core::Lake::open(&start, limits(120)).unwrap();
    put(&l, "CREATE TABLE s.t(i INT); INSERT INTO s.t VALUES (2)").await;
    let impact = l
        .rows("FROM gloss.column_impact('s','t','i') WHERE object_name='w'")
        .await;
    assert_eq!(impact.len(), 1, "{impact:?}");
}

#[tokio::test]
async fn a_literal_is_not_an_input_and_a_filter_affects_rows_only() {
    let l = lake();
    put(
        &l,
        "CREATE SCHEMA s; CREATE TABLE s.t(i INT, active BOOLEAN);
        CREATE VIEW s.v AS SELECT 42 AS answer FROM query_table('s.t') WHERE active",
    )
    .await;
    let q = l
        .rows("SELECT basis FROM gloss.column_impact('s','t','active') WHERE object_name='v'")
        .await;
    assert_eq!(q.len(), 1, "{q:?}");
    assert_eq!(q[0]["basis"], "rows");
    assert!(
        l.rows("FROM gloss.column_impact('s','t','i') WHERE object_name='v'")
            .await
            .is_empty()
    );
    assert!(
        l.rows("FROM gloss.downstream('s','v') WHERE object_name='v'")
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn a_column_named_star_is_distinct_from_row_membership() {
    let l = lake();
    put(
        &l,
        r#"CREATE SCHEMA s; CREATE TABLE s.t("*" INT, i INT);
        CREATE VIEW s.v AS SELECT "*" AS k, i FROM s.t;
        CREATE VIEW s.w AS SELECT count(*) AS n FROM s.v"#,
    )
    .await;
    let affected = l
        .rows("SELECT object_name, column_name FROM gloss.column_impact('s','t','*')")
        .await;
    assert_eq!(affected.len(), 1, "{affected:?}");
    assert_eq!(affected[0]["column_name"], "k");
}

#[tokio::test]
async fn an_indirect_dependency_survives_a_missing_input_and_goes_away_on_replacement() {
    let l = lake();
    put(
        &l,
        "CREATE SCHEMA s; CREATE TABLE s.t(i INT); CREATE VIEW s.v AS FROM query_table('s.t')",
    )
    .await;
    let a = put(&l, "DROP TABLE s.t").await;
    assert_eq!(a.state_after_call.views_broken.len(), 1, "{a:?}");
    let q = "SELECT basis FROM gloss.column_lineage('s','v')";
    assert_eq!(l.rows(q).await[0]["basis"], "not read");
    put(
        &l,
        "CREATE OR REPLACE VIEW s.v AS SELECT 1 AS i; CREATE TABLE s.t(i INT)",
    )
    .await;
    assert!(l.rows("FROM gloss.downstream('s','t')").await.is_empty());
    assert_eq!(l.rows(q).await[0]["basis"], "value");
}

#[tokio::test]
async fn an_unserializable_indirect_input_is_reported_and_reconsidered() {
    let l = lake();
    let file = l.file("f.csv", "x\n1\n");
    put(
        &l,
        &format!(
            r#"CREATE SCHEMA s; CREATE SCHEMA o; CREATE SCHEMA o._build;
        CREATE TABLE s.t(i INT);
        CREATE VIEW o._build.v AS SELECT i FROM query_table('s.t'), read_csv('{file}');
        COMMENT ON VIEW o._build.v IS '{{"table":["o","v"]}}'"#
        ),
    )
    .await;
    let impact=l.rows("SELECT basis FROM gloss.column_impact('s','t','i') WHERE object_name='v' AND part='_build'").await;
    assert_eq!(impact[0]["basis"], "not read");
    put(&l, "INSERT INTO s.t VALUES(7)").await;
    assert_eq!(l.rows("FROM o.v").await.len(), 1);
}
