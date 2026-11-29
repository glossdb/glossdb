//! The call as an agent and a person make it, on a new lake. The schema
//! `s`, the table `t`, its columns and the property `p` carry no meaning.

use glossdb_lake::{Actor, ActorKind, Called, Config, LakeError, Outcome, Plane, rows_as_text};

fn agent() -> Actor {
    Actor {
        kind: ActorKind::Agent,
        id: "a1".into(),
    }
}

fn person() -> Actor {
    Actor {
        kind: ActorKind::Person,
        id: "p1".into(),
    }
}

async fn lake(dir: &std::path::Path) -> Plane {
    Plane::open(Config::directory(dir))
        .await
        .expect("the lake opens")
}

/// The cells of a call's last read, as text.
fn cells(called: &Called) -> Vec<Vec<Option<String>>> {
    match called.outcomes.last() {
        Some(Outcome::Rows { batches, .. }) => rows_as_text(batches),
        other => panic!("the last statement is no read: {other:?}"),
    }
}

async fn read(plane: &Plane, sql: &str) -> Vec<Vec<Option<String>>> {
    cells(
        &plane
            .call(person(), None, sql, None)
            .await
            .expect("the read runs"),
    )
}

const SETUP: &str = "CREATE SCHEMA s; \
    CREATE TABLE s.t AS SELECT * FROM (VALUES (1, 2.0), (2, 96.0)) v(a, n);";

const DECLARE_P: &str = r#"INSERT INTO gloss.property VALUES ('p', '{"x":"DOUBLE"}', 'a number a query multiplies by');"#;

#[tokio::test]
async fn a_write_without_a_reason_is_refused_and_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let plane = lake(dir.path()).await;
    let refused = plane.call(agent(), None, SETUP, None).await.unwrap_err();
    assert_eq!(refused.code(), Some("no_reason"));
    assert!(plane.schemas().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_call_writes_who_and_why_to_the_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let plane = lake(dir.path()).await;
    let called = plane.call(agent(), None, SETUP, Some("r1")).await.unwrap();
    let snapshot = called.snapshot.expect("a write commits a snapshot");
    let row = read(
        &plane,
        &format!(
            "SELECT author, commit_message FROM lake.snapshots() WHERE snapshot_id = {snapshot}"
        ),
    )
    .await;
    assert_eq!(row[0][0].as_deref(), Some("agent:a1"));
    assert_eq!(row[0][1].as_deref(), Some("r1"));
    assert_eq!(plane.schemas().await.unwrap(), vec!["s".to_string()]);
}

#[tokio::test]
async fn a_comment_is_facts_by_declared_key_in_their_shape_or_the_whole_call_rolls_back() {
    let dir = tempfile::tempdir().unwrap();
    let plane = lake(dir.path()).await;
    plane.call(agent(), None, SETUP, Some("r1")).await.unwrap();

    let plain = plane
        .call(
            agent(),
            None,
            "COMMENT ON COLUMN s.t.n IS 'text'",
            Some("r2"),
        )
        .await
        .unwrap_err();
    assert_eq!(plain.code(), Some("comment_not_facts"));

    let undeclared = plane
        .call(
            agent(),
            None,
            r#"COMMENT ON COLUMN s.t.n IS '{"p": {"x": 48}}'"#,
            Some("r2"),
        )
        .await
        .unwrap_err();
    assert_eq!(undeclared.code(), Some("undeclared_property"));

    // the property declared in the same call counts; a wrong value rolls the
    // declaration back with the comment and the view
    let wrong = plane
        .call(
            agent(),
            None,
            &format!(
                r#"{DECLARE_P}
                   CREATE VIEW s.v AS SELECT a, n FROM s.t;
                   COMMENT ON COLUMN s.t.n IS '{{"p": {{"x": "many"}}}}'"#
            ),
            Some("r2"),
        )
        .await
        .unwrap_err();
    assert_eq!(wrong.code(), Some("wrong_shape"));
    assert!(matches!(
        wrong,
        LakeError::Statement { .. } | LakeError::Refused { .. }
    ));
    let left = read(
        &plane,
        "SELECT (SELECT count(*) FROM gloss.property WHERE name = 'p'), \
                (SELECT count(*) FROM duckdb_views() WHERE database_name = 'lake' AND view_name = 'v')",
    )
    .await;
    assert_eq!(left[0], vec![Some("0".to_string()), Some("0".to_string())]);
}

#[tokio::test]
async fn a_stated_fact_is_in_the_ledger_and_a_query_reads_it() {
    let dir = tempfile::tempdir().unwrap();
    let plane = lake(dir.path()).await;
    plane.call(agent(), None, SETUP, Some("r1")).await.unwrap();
    let called = plane
        .call(
            agent(),
            None,
            &format!(
                r#"{DECLARE_P}
                   COMMENT ON COLUMN s.t.n IS '{{"p": {{"x": 48}}}}';
                   CREATE VIEW s.v AS
                     SELECT a, n * (gloss.fact('s.t.n', 'p')->>'x')::DOUBLE AS m FROM s.t;"#
            ),
            Some("r2"),
        )
        .await
        .unwrap();
    assert_eq!(called.stated, 1);
    let ledger = read(
        &plane,
        "SELECT subject, key, actor_kind, actor, reason FROM gloss.statement",
    )
    .await;
    assert_eq!(
        ledger[0],
        ["s.t.n", "p", "agent", "a1", "r2"].map(|c| Some(c.to_string()))
    );
    let m = read(&plane, "SELECT m FROM s.v WHERE a = 1").await;
    assert_eq!(m[0][0].as_deref(), Some("96.0"));

    // a person changes the stated value: the figure moves, the view does not
    let changed = plane
        .call(
            person(),
            None,
            r#"COMMENT ON COLUMN s.t.n IS '{"p": {"x": 40}}'"#,
            Some("r3"),
        )
        .await
        .unwrap();
    let m = read(&plane, "SELECT m FROM s.v WHERE a = 1").await;
    assert_eq!(m[0][0].as_deref(), Some("80.0"));

    // the figure as it was before that change, with the value of then
    let before = changed.snapshot.unwrap() - 1;
    let m = read(
        &plane,
        &format!("SELECT m FROM s.v AT (VERSION => {before}) WHERE a = 1"),
    )
    .await;
    assert_eq!(m[0][0].as_deref(), Some("96.0"));

    // an agent does not replace what a person stated
    let refused = plane
        .call(
            agent(),
            None,
            r#"COMMENT ON COLUMN s.t.n IS '{"p": {"x": 48}}'"#,
            Some("r4"),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Some("stated_by_a_person"));
    let history = read(
        &plane,
        "SELECT actor_kind, value::JSON->>'x' FROM gloss.statement WHERE key = 'p' ORDER BY stated_at",
    )
    .await;
    assert_eq!(history.len(), 2);
    assert_eq!(
        history[1],
        vec![Some("person".to_string()), Some("40".to_string())]
    );
}

#[tokio::test]
async fn a_check_is_a_view_run_after_each_write_with_its_count_stored() {
    let dir = tempfile::tempdir().unwrap();
    let plane = lake(dir.path()).await;
    plane.call(agent(), None, SETUP, Some("r1")).await.unwrap();
    let called = plane
        .call(
            agent(),
            None,
            r#"CREATE VIEW s.c AS SELECT * FROM s.t WHERE n < 10;
               COMMENT ON VIEW s.c IS '{"check": {"rule": "n is at least 10"}}';"#,
            Some("r2"),
        )
        .await
        .unwrap();
    assert_eq!(called.checks.len(), 1);
    assert_eq!(called.checks[0].view, "s.c");
    assert_eq!(called.checks[0].broken_rows, Some(1));
    let stored = read(
        &plane,
        "SELECT broken_rows, sample IS NOT NULL, snapshot_id FROM gloss.check_result \
         ORDER BY checked_at DESC LIMIT 1",
    )
    .await;
    assert_eq!(stored[0][0].as_deref(), Some("1"));
    assert_eq!(stored[0][1].as_deref(), Some("true"));
    assert_eq!(stored[0][2], called.snapshot.map(|s| s.to_string()));

    // the row that broke the rule is corrected: the check is green
    let called = plane
        .call(
            agent(),
            None,
            "UPDATE s.t SET n = 20 WHERE a = 1",
            Some("r3"),
        )
        .await
        .unwrap();
    assert_eq!(called.checks[0].broken_rows, Some(0));
}

#[tokio::test]
async fn the_ledger_and_the_engines_switches_are_not_an_agents_to_write() {
    let dir = tempfile::tempdir().unwrap();
    let plane = lake(dir.path()).await;
    for (statement, code) in [
        (
            "INSERT INTO gloss.approval VALUES ('s.t', 'n1')",
            "kept_table",
        ),
        ("DELETE FROM gloss.statement", "kept_table"),
        (
            "CALL lake.set_option('require_commit_message', false)",
            "closed",
        ),
        ("COMMIT", "closed"),
        ("DETACH lake", "closed"),
    ] {
        let refused = plane
            .call(agent(), None, statement, Some("r1"))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), Some(code), "{statement}");
    }
    // a person approves
    plane
        .call(
            person(),
            None,
            "INSERT INTO gloss.approval VALUES ('s.t', 'n1')",
            Some("r2"),
        )
        .await
        .unwrap();
}
