//! The object graph and the column mappings of a bound query must agree, even for a name in a string.

mod common;
use common::{Scratch, lake, limits};

async fn put(l: &Scratch, sql: &str) -> glossdb_core::Answer {
    let a = l.write("agent:test", "dependency test", sql).await.unwrap();
    assert!(a.failed_after_call.is_empty(), "{a:?}");
    a
}

#[tokio::test]
async fn a_computed_input_agrees_across_writes_checks_and_both_graph_directions() {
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
    let check = "SELECT rows_found, snapshot_id FROM gloss.checks('c') WHERE object_name='bad'";
    let first = l.rows(check).await;
    assert_eq!(first[0]["rows_found"], 0);
    let answer = put(&l, "INSERT INTO s.t VALUES(1)").await;
    let checks = answer.state_after_call.checks;
    assert_eq!(checks.len(), 1, "{checks:?}");
    assert_eq!(checks[0]["check"], "c._checks.bad");
    assert_eq!(checks[0]["rows_found"], 1);
    let next = l.rows(check).await;
    assert_eq!(next[0]["rows_found"], 1);
    assert_ne!(first[0]["snapshot_id"], next[0]["snapshot_id"]);
    let row = l
        .rows("SELECT result FROM gloss.contract('c') WHERE part='_checks' AND object_name='bad'")
        .await;
    assert_eq!(row[0]["result"]["rows_found"], 1);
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
        r#"CREATE VIEW o._build.a AS FROM query_table('o.' || 'z');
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
    put(&l, "CREATE VIEW s.indirect AS FROM query('FROM s.t')").await;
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
    let incremental = l.read(model).await.unwrap();
    assert_eq!(incremental[0].len(), 1);
    assert_eq!(incremental[0][0]["object_name"], "u");
    let start = glossdb_engine::start::workspace(l.dir.path());
    drop(l.lake);
    l.lake = glossdb_core::Lake::open(&start, limits(120)).unwrap();
    assert_eq!(l.read(model).await.unwrap(), incremental);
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
        "CREATE SCHEMA s; CREATE TABLE s.t(i INT); CREATE VIEW s.v AS FROM query_table('s.' || 't')",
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
async fn a_literal_table_name_remains_a_dependency_when_a_file_prevents_plan_serialization() {
    let l = lake();
    let file = l.file("f.csv", "x\n1\n");
    put(
        &l,
        &format!(
            r#"CREATE SCHEMA s; CREATE SCHEMA o; CREATE SCHEMA o._build;
        CREATE TABLE s."t.x"(i INT); CREATE TABLE s.u(i INT);
        CREATE VIEW o._build.v AS SELECT i FROM query_table('s."t.x"'), read_csv('{file}');
        COMMENT ON VIEW o._build.v IS '{{"table":["o","v"]}}'"#
        ),
    )
    .await;
    let impact = l
        .rows("FROM gloss.column_impact('s','t.x','i') WHERE part='_build'")
        .await;
    assert_eq!(impact[0]["basis"], "not read");
    assert!(
        l.rows("FROM gloss.column_impact('s','u','i')")
            .await
            .is_empty()
    );
    put(&l, r#"INSERT INTO s."t.x" VALUES(7)"#).await;
    assert_eq!(l.rows("FROM o.v").await.len(), 1);
}

#[tokio::test]
async fn cycles_refuse_the_delivery_without_blocking_an_independent_source() {
    let l = lake();
    put(
        &l,
        "CREATE SCHEMA a; CREATE SCHEMA a._build; CREATE SCHEMA b; CREATE SCHEMA b._build;
        CREATE TABLE a.x AS SELECT 1 AS i; CREATE TABLE a.y AS SELECT 2 AS i",
    )
    .await;
    let a = l.write("agent:a", "cycle", r#"
        CREATE VIEW a._build.x AS FROM a.y; COMMENT ON VIEW a._build.x IS '{"table":["a","x"]}';
        CREATE VIEW a._build.y AS FROM a.x; COMMENT ON VIEW a._build.y IS '{"table":["a","y"]}';
        CREATE VIEW a._build.z AS SELECT 3 AS i; COMMENT ON VIEW a._build.z IS '{"table":["a","z"]}';
        CREATE VIEW b._build.z AS SELECT 4 AS i; COMMENT ON VIEW b._build.z IS '{"table":["b","z"]}'"#).await.unwrap();
    assert_eq!(a.failed_after_call.len(), 3, "{a:?}");
    assert_eq!(l.rows("FROM a.x").await[0]["i"], 1);
    assert_eq!(l.rows("FROM a.y").await[0]["i"], 2);
    assert!(l.read("FROM a.z").await.is_err());
    assert_eq!(l.rows("FROM b.z").await[0]["i"], 4);
}

#[tokio::test]
async fn ambiguous_producers_are_refused_until_retargeted() {
    let l = lake();
    let a = l.write(
        "agent:a",
        "two producers",
        r#"CREATE SCHEMA s; CREATE SCHEMA s._build;
      CREATE VIEW s._build.a AS SELECT 1 AS i; COMMENT ON VIEW s._build.a IS '{"table":["s","T"]}';
      CREATE VIEW s._build.b AS SELECT 2 AS i; COMMENT ON VIEW s._build.b IS '{"table":["s","t"]}'"#).await.unwrap();
    assert_eq!(a.failed_after_call.len(), 2, "{a:?}");
    assert!(l.read("FROM s.t").await.is_err());
    put(
        &l,
        r#"COMMENT ON VIEW s._build.b IS '{"table":["s","Other"],"key":["i"]}';
       INSERT INTO s._gloss.load VALUES ('retry')"#,
    )
    .await;
    assert_eq!(l.rows("FROM s.t").await[0]["i"], 1);
    assert_eq!(l.rows("FROM s.other").await[0]["i"], 2);
    assert_eq!(l.rows("FROM s._rows.other").await.len(), 1);
    let producer = l.rows("FROM gloss.upstream('s','other')").await;
    assert_eq!(producer.len(), 1);
    assert_eq!(producer[0]["object_name"], "b");
    let row = l.rows(
        "SELECT result FROM gloss.contract('s') WHERE object_name='Other' AND part='' AND column_name=''",
    ).await;
    assert_eq!(row[0]["result"]["rows_delivered"], 1);
}

#[tokio::test]
async fn authored_metadata_reaches_only_explicit_readers() {
    let l = lake();
    put(
        &l,
        r#"CREATE SCHEMA s; CREATE SCHEMA o; CREATE SCHEMA o._build;
        CREATE VIEW o._build.v AS SELECT count(*) AS n FROM s._gloss.question;
        COMMENT ON VIEW o._build.v IS '{"table":["o","v"]}'"#,
    )
    .await;
    assert_eq!(l.rows("FROM o.v").await[0]["n"], 0);
    put(
        &l,
        "INSERT INTO s._gloss.question (question_id, question) VALUES ('q', 'Why?')",
    )
    .await;
    assert_eq!(l.rows("FROM o.v").await[0]["n"], 1);
}

#[tokio::test]
async fn retargeting_to_an_existing_table_moves_the_dependency_and_the_key() {
    let l = lake();
    put(
        &l,
        r#"CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE TABLE s."New.Name"(i INT);
        CREATE VIEW s._build.v AS SELECT 42 AS i;
        COMMENT ON VIEW s._build.v IS '{"table":["s","old"],"key":["i"]}'"#,
    )
    .await;
    put(
        &l,
        r#"COMMENT ON VIEW s._build.v IS '{"table":["S","new.name"],"key":["i"]}'"#,
    )
    .await;
    assert_eq!(l.rows(r#"FROM s."New.Name""#).await[0]["i"], 42);
    assert!(l.rows("FROM gloss.upstream('s','old')").await.is_empty());
    let targets = l
        .rows("FROM gloss.downstream('s','v',of_part := '_build') WHERE part=''")
        .await;
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0]["object_name"], "New.Name");
    let rows = l
        .rows("SELECT object_name FROM gloss.contract('s') WHERE part='' AND result IS NOT NULL")
        .await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["object_name"], "New.Name");
    // Once created a row view stays. Only the new target should flag duplicate keys.
    put(
        &l,
        r#"INSERT INTO s.old VALUES (42); INSERT INTO s."New.Name" VALUES (42)"#,
    )
    .await;
    assert!(
        l.rows("FROM s._rows.old WHERE len(violations) > 0")
            .await
            .is_empty()
    );
    let flagged = l
        .rows(r#"FROM s._rows."New.Name" WHERE list_contains(violations, 'key: repeats')"#)
        .await;
    assert_eq!(flagged.len(), 2);
}

#[tokio::test]
async fn repairing_a_missing_input_with_an_empty_table_refreshes_all_observers() {
    let mut l = lake();
    put(
        &l,
        r#"CREATE SCHEMA s; CREATE SCHEMA o; CREATE SCHEMA o._build; CREATE SCHEMA o._checks;
        CREATE TABLE s.t AS SELECT 42 AS i;
        CREATE MACRO s.lookup(n) AS TABLE FROM query_table(n);
        CREATE VIEW s.input AS FROM s.lookup('s.t');
        CREATE VIEW o._build.v AS SELECT i FROM s.input;
        COMMENT ON VIEW o._build.v IS '{"table":["o","v"]}'"#,
    )
    .await;
    put(
        &l,
        "CREATE VIEW o._checks.bad AS FROM o.v; CREATE SCHEMA s._checks; CREATE VIEW s._checks.control AS SELECT 1",
    )
    .await;
    assert_eq!(l.rows("FROM o.v").await.len(), 1);
    put(&l, "DROP TABLE s.t").await;
    let start = glossdb_engine::start::workspace(l.dir.path());
    drop(l.lake);
    l.lake = glossdb_core::Lake::open(&start, limits(120)).unwrap();
    let a = put(&l, "CREATE TABLE s.t(i INT)").await;
    assert_eq!(l.rows("FROM o.v").await, l.rows("FROM o._build.v").await);
    assert_eq!(a.state_after_call.checks.len(), 1, "{a:?}");
    assert_eq!(a.state_after_call.checks[0]["check"], "o._checks.bad");
    assert_eq!(a.state_after_call.checks[0]["rows_found"], 0);
    let check = l
        .rows("SELECT rows_found FROM gloss.checks('o') WHERE object_name='bad'")
        .await;
    assert_eq!(check[0]["rows_found"], 0);
    for query in [
        "FROM gloss.column_lineage('o','v') WHERE in_schema='s' AND in_column='i'",
        "FROM gloss.column_impact('s','t','i') WHERE object_name='v' AND part=''",
        "FROM gloss.upstream('o','v') WHERE object_name='t'",
        "FROM gloss.downstream('s','t') WHERE object_name='v' AND part=''",
    ] {
        assert_eq!(l.rows(query).await.len(), 1, "{query}");
    }
}

#[tokio::test]
async fn independent_file_lookups_with_known_tables_do_not_block_each_other() {
    let l = lake();
    let file = l.file("f.csv", "x\n1\n");
    put(
        &l,
        &format!(
            r#"CREATE SCHEMA s; CREATE SCHEMA o; CREATE SCHEMA o._build;
        CREATE TABLE s.t(i INT);
        CREATE MACRO s.data() AS TABLE FROM s.t;
        CREATE VIEW o._build.a AS SELECT i FROM s.data(), read_csv('{file}');
        COMMENT ON VIEW o._build.a IS '{{"table":["o","a"]}}';
        CREATE VIEW o._build.b AS SELECT i FROM s.data(), read_csv('{file}');
        COMMENT ON VIEW o._build.b IS '{{"table":["o","b"]}}'"#
        ),
    )
    .await;
    put(&l, "INSERT INTO s.t VALUES (5)").await;
    assert_eq!(l.rows("FROM o.a").await, l.rows("FROM o.b").await);
    assert_eq!(l.rows("FROM o.a").await.len(), 1);
}

#[tokio::test]
async fn a_file_path_is_an_external_input_even_with_a_local_cte() {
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

#[tokio::test]
async fn repairing_a_column_can_change_values_without_inserting_a_row() {
    let l = lake();
    put(
        &l,
        r#"CREATE SCHEMA s; CREATE SCHEMA o; CREATE SCHEMA o._build;
        CREATE TABLE s.t AS SELECT 1 AS i, 2 AS j;
        CREATE VIEW o._build.v AS SELECT i FROM s.t;
        COMMENT ON VIEW o._build.v IS '{"table":["o","v"]}'"#,
    )
    .await;
    put(&l, "ALTER TABLE s.t DROP COLUMN i").await;
    put(&l, "ALTER TABLE s.t ADD COLUMN i INT DEFAULT 7").await;
    assert_eq!(l.rows("FROM o.v").await, l.rows("FROM o._build.v").await);
}

#[tokio::test]
async fn unrelated_writes_neither_load_nor_rebind_a_file_behind_a_macro() {
    let l = lake();
    let file = l.file("delivery.csv", "i\n1\n");
    put(
        &l,
        &format!(
            r#"CREATE SCHEMA s; CREATE TABLE s.t(i INT);
        CREATE SCHEMA o; CREATE SCHEMA o._build;
        CREATE MACRO o.file_rows() AS TABLE FROM read_csv('{file}');
        CREATE VIEW o._build.v AS FROM o.file_rows();
        COMMENT ON VIEW o._build.v IS '{{"table":["o","v"]}}'"#
        ),
    )
    .await;
    let server = "SELECT count(*) AS n FROM lake.snapshots() WHERE author='server'";
    let before = l.rows(server).await;
    l.file("delivery.csv", "i\n2\n");
    let a = put(&l, "INSERT INTO s.t VALUES (7)").await;
    assert!(a.state_after_call.load_changed.is_empty(), "{a:?}");
    assert_eq!(l.rows("FROM o.v").await[0]["i"], 1);
    assert!(
        l.rows("FROM gloss.column_impact('s','t','i')")
            .await
            .is_empty()
    );
    // A fresh bind would see a different column even if no rows were delivered.
    l.file("delivery.csv", "changed\n3\n");
    put(&l, "CREATE VIEW s.other AS FROM s.t").await;
    let cols = l
        .rows("SELECT column_name FROM gloss.columns WHERE schema_name='o' AND part='_build'")
        .await;
    assert_eq!(cols[0]["column_name"], "i");
    assert_eq!(l.rows(server).await, before);
    l.file("delivery.csv", "i\n4\n");
    put(&l, "INSERT INTO o._gloss.load VALUES ('intentional')").await;
    assert_eq!(l.rows("FROM o.v").await[0]["i"], 4);
}

#[tokio::test]
async fn an_idle_producer_in_another_schema_cannot_block_a_delivery() {
    let l = lake();
    put(
        &l,
        r#"CREATE SCHEMA a; CREATE SCHEMA a._build; CREATE SCHEMA b; CREATE SCHEMA b._build;
        CREATE VIEW a._build.v AS SELECT 1 AS i;
        COMMENT ON VIEW a._build.v IS '{"table":["a","t"],"key":["i"]}'"#,
    )
    .await;
    put(
        &l,
        r#"CREATE VIEW b._build.w AS SELECT 2 AS i;
        COMMENT ON VIEW b._build.w IS '{"table":["A","T"]}'"#,
    )
    .await;
    assert_eq!(l.rows("FROM a.t").await[0]["i"], 2);
    put(&l, "INSERT INTO a._gloss.load VALUES ('only a')").await;
    assert_eq!(l.rows("FROM a.t").await[0]["i"], 1);
    assert_eq!(l.rows("FROM a._rows.t").await.len(), 1);
}
