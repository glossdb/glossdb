//! The call as an agent and a person make it, on a new lake. The schema
//! `s`, the table `t`, its columns and the property `p` carry no meaning.

use glossdb_core::{Actor, ActorKind, Called, Check, Config, Lake, Outcome};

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

async fn open(dir: &std::path::Path) -> Lake {
    Lake::open(Config::directory(dir))
        .await
        .expect("the lake opens")
}

/// The cells of a call's last read, as text.
fn cells(called: &Called) -> Vec<Vec<Option<String>>> {
    match called.outcomes.last() {
        Some(Outcome::Rows(rows)) => rows.texts(),
        other => panic!("the last statement is no read: {other:?}"),
    }
}

async fn read(lake_: &Lake, sql: &str) -> Vec<Vec<Option<String>>> {
    cells(
        &lake_
            .call(person(), None, sql, None)
            .await
            .expect("the read runs"),
    )
}

/// The checks of the schema `s` a call ran: a lake has its own in
/// `quality`, and those run too.
fn ran(called: &Called) -> Vec<&Check> {
    called
        .checks
        .iter()
        .filter(|c| c.view.starts_with("s."))
        .collect()
}

fn text(cells: &[&str]) -> Vec<Option<String>> {
    cells.iter().map(|c| Some((*c).to_string())).collect()
}

const SETUP: &str = "CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE SCHEMA s._checks; \
    CREATE TABLE s.t AS SELECT * FROM (VALUES (1, 2.0), (2, 96.0)) v(a, n);";

const DECLARE_P: &str =
    r#"INSERT INTO gloss.property (name, shape, description) VALUES ('p', '{"x":"DOUBLE"}', 'd');"#;

#[tokio::test]
async fn a_write_without_a_reason_is_refused_and_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    let refused = lake_.call(agent(), None, SETUP, None).await.unwrap_err();
    assert_eq!(refused.code(), Some("no_reason"));
    assert!(lake_.schemas().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_call_writes_who_and_why_to_the_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    let called = lake_.call(agent(), None, SETUP, Some("r1")).await.unwrap();
    let snapshot = called.snapshot.expect("a write commits a snapshot");
    let row = read(
        &lake_,
        &format!(
            "SELECT author, commit_message FROM lake.snapshots() WHERE snapshot_id = {snapshot}"
        ),
    )
    .await;
    assert_eq!(row[0], text(&["agent:a1", "r1"]));
    assert_eq!(lake_.schemas().await.unwrap(), vec!["s".to_string()]);
}

#[tokio::test]
async fn a_comment_is_facts_by_declared_key_in_their_shape_with_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_.call(agent(), None, SETUP, Some("r1")).await.unwrap();
    for (comment, code) in [
        ("text", "comment_not_facts"),
        (r#"{"p": {"x": 48}, "reason": "w"}"#, "undeclared_property"),
    ] {
        let refused = lake_
            .call(
                agent(),
                None,
                &format!("COMMENT ON COLUMN s.t.n IS '{comment}'"),
                Some("r2"),
            )
            .await
            .unwrap_err();
        assert_eq!(refused.code(), Some(code), "{comment}");
    }
    // the property declared in the same call counts; a wrong value, or a
    // comment without a reason, rolls the declaration back with the view
    for (comment, code) in [
        (r#"{"p": {"x": "many"}, "reason": "w"}"#, "wrong_shape"),
        (r#"{"p": {"x": 48}}"#, "no_reason_on_comment"),
        (r#"{"p": {"x": 48}, "reason": " "}"#, "no_reason_on_comment"),
    ] {
        let refused = lake_
            .call(
                agent(),
                None,
                &format!(
                    "{DECLARE_P} CREATE VIEW s.v AS SELECT a, n FROM s.t; \
                     COMMENT ON COLUMN s.t.n IS '{comment}'"
                ),
                Some("r2"),
            )
            .await
            .unwrap_err();
        assert_eq!(refused.code(), Some(code), "{comment}");
        let left = read(
            &lake_,
            "SELECT (SELECT count(*) FROM gloss.property WHERE name = 'p'), \
                    (SELECT count(*) FROM duckdb_views() WHERE database_name = 'lake' AND view_name = 'v')",
        )
        .await;
        assert_eq!(left[0], text(&["0", "0"]), "{comment}");
    }
}

#[tokio::test]
async fn a_stated_fact_is_in_the_ledger_with_its_own_reason_and_a_query_reads_it() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_.call(agent(), None, SETUP, Some("r1")).await.unwrap();
    let called = lake_
        .call(
            agent(),
            None,
            &format!(
                r#"{DECLARE_P}
                   COMMENT ON COLUMN s.t.n IS '{{"p": {{"x": 48}}, "reason": "w1"}}';
                   COMMENT ON COLUMN s.t.a IS '{{"p": {{"x": 1}}, "reason": "w2"}}';
                   CREATE VIEW s.v AS
                     SELECT a, n * (gloss.fact('s.t.n', 'p')->>'x')::DOUBLE AS m FROM s.t;"#
            ),
            Some("r2"),
        )
        .await
        .unwrap();
    assert_eq!(called.stated, 2);
    // each fact carries its comment's reason, not the call's
    let ledger = read(
        &lake_,
        "SELECT subject, key, reason, actor_kind, actor FROM gloss.statement \
         WHERE schema_name = 's' ORDER BY subject",
    )
    .await;
    assert_eq!(ledger[0], text(&["s.t.a", "p", "w2", "agent", "a1"]));
    assert_eq!(ledger[1], text(&["s.t.n", "p", "w1", "agent", "a1"]));
    let m = read(&lake_, "SELECT m FROM s.v WHERE a = 1").await;
    assert_eq!(m[0][0].as_deref(), Some("96.0"));

    // a person changes the stated value: the figure moves, the view does not
    let changed = lake_
        .call(
            person(),
            None,
            r#"COMMENT ON COLUMN s.t.n IS '{"p": {"x": 40}, "reason": "w3"}'"#,
            Some("r3"),
        )
        .await
        .unwrap();
    let m = read(&lake_, "SELECT m FROM s.v WHERE a = 1").await;
    assert_eq!(m[0][0].as_deref(), Some("80.0"));

    // the figure as it was before that change, with the value of then
    let before = changed.snapshot.unwrap() - 1;
    let m = read(
        &lake_,
        &format!("SELECT m FROM s.v AT (VERSION => {before}) WHERE a = 1"),
    )
    .await;
    assert_eq!(m[0][0].as_deref(), Some("96.0"));

    // an agent does not replace what a person stated
    let refused = lake_
        .call(
            agent(),
            None,
            r#"COMMENT ON COLUMN s.t.n IS '{"p": {"x": 48}, "reason": "w4"}'"#,
            Some("r4"),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Some("stated_by_a_person"));
    let history = read(
        &lake_,
        "SELECT actor_kind, value::JSON->>'x', reason FROM gloss.statement \
         WHERE subject = 's.t.n' ORDER BY stated_at",
    )
    .await;
    assert_eq!(history.len(), 2);
    assert_eq!(history[1], text(&["person", "40", "w3"]));
}

#[tokio::test]
async fn a_check_is_a_view_run_after_each_write_with_its_rule_and_count_stored() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_.call(agent(), None, SETUP, Some("r1")).await.unwrap();
    let called = lake_
        .call(
            agent(),
            None,
            r#"CREATE VIEW s._checks.c AS SELECT * FROM s.t WHERE n < 10;
               COMMENT ON VIEW s._checks.c IS '{"check": {"rule": "k1", "severity": "major"}, "reason": "w1"}';"#,
            Some("r2"),
        )
        .await
        .unwrap();
    assert_eq!(ran(&called).len(), 1);
    assert_eq!(ran(&called)[0].view, "s._checks.c");
    assert_eq!(ran(&called)[0].broken_rows, Some(1));
    let stored = read(
        &lake_,
        "SELECT rule, broken_rows, sample IS NOT NULL, snapshot_id FROM gloss.check_result \
         WHERE schema_name = 's._checks' ORDER BY checked_at DESC LIMIT 1",
    )
    .await;
    assert_eq!(stored[0][..3], text(&["k1", "1", "true"])[..]);
    assert_eq!(stored[0][3], called.snapshot.map(|s| s.to_string()));

    // the row that broke the rule is corrected: the check is green
    let called = lake_
        .call(
            agent(),
            None,
            "UPDATE s.t SET n = 20 WHERE a = 1",
            Some("r3"),
        )
        .await
        .unwrap();
    assert_eq!(ran(&called)[0].broken_rows, Some(0));

    // a check's state is its newest result; a dropped check keeps its
    // history and has no state
    let state = "SELECT check_view, broken_rows FROM gloss.check_state WHERE check_view LIKE 's.%'";
    assert_eq!(read(&lake_, state).await, vec![text(&["s._checks.c", "0"])]);
    lake_
        .call(agent(), None, "DROP VIEW s._checks.c", Some("r4"))
        .await
        .unwrap();
    assert!(read(&lake_, state).await.is_empty());
    let history = read(
        &lake_,
        "SELECT count(*) FROM gloss.check_result WHERE schema_name = 's._checks'",
    )
    .await;
    assert_eq!(history[0], text(&["2"]));
}

#[tokio::test]
async fn a_row_a_caller_writes_is_stamped_with_who_and_when() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_
        .call(
            agent(),
            None,
            "INSERT INTO gloss.question (subjects, question, evidence) VALUES (['s.t.n'], 'q1', 'e1'); \
             INSERT INTO gloss.relationship (from_table, from_columns, to_table, to_columns) VALUES ('s.t', ['a'], 's.u', ['a']);",
            Some("r1"),
        )
        .await
        .unwrap();
    for table in ["question", "relationship"] {
        let row = read(
            &lake_,
            &format!(
                "SELECT id IS NOT NULL, actor_kind, actor, stated_at IS NOT NULL FROM gloss.{table}"
            ),
        )
        .await;
        assert_eq!(row[0], text(&["true", "agent", "a1", "true"]), "{table}");
    }
    // a person answers and approves; the approval names the snapshot they saw
    let seen = read(&lake_, "SELECT max(snapshot_id) FROM lake.snapshots()").await[0][0].clone();
    lake_
        .call(
            person(),
            None,
            "INSERT INTO gloss.decision (question_id, answer) SELECT id, 'x' FROM gloss.question; \
             INSERT INTO gloss.approval (subject, note) VALUES ('s.t', 'n1');",
            Some("r2"),
        )
        .await
        .unwrap();
    let decided = read(
        &lake_,
        "SELECT d.actor_kind, d.actor, q.question FROM gloss.decision d JOIN gloss.question q ON q.id = d.question_id",
    )
    .await;
    assert_eq!(decided[0], text(&["person", "p1", "q1"]));
    let approved = read(&lake_, "SELECT actor_kind, snapshot_id FROM gloss.approval").await;
    assert_eq!(approved[0], vec![Some("person".to_string()), seen]);
}

#[tokio::test]
async fn the_ledger_and_the_engines_switches_are_not_an_agents_to_write() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    for (statement, code) in [
        (
            "INSERT INTO gloss.approval (subject) VALUES ('s.t')",
            "kept_table",
        ),
        ("DELETE FROM gloss.statement", "kept_table"),
        (
            "INSERT INTO gloss.measurement (subject) VALUES ('s.t')",
            "kept_table",
        ),
        ("DROP VIEW gloss.drift", "kept_table"),
        (
            "CALL lake.set_option('require_commit_message', false)",
            "closed",
        ),
        ("COMMIT", "closed"),
        ("DETACH lake", "closed"),
        ("SET threads = 2", "closed"),
        ("RESET threads", "closed"),
        ("PRAGMA threads = 2", "closed"),
        ("COPY (SELECT 1) TO 'x.csv'", "closed"),
        ("EXPLAIN ANALYZE DELETE FROM gloss.property", "closed"),
        ("CHECKPOINT", "closed"),
        // the same switch, reached through a query
        (
            "SELECT * FROM ducklake_set_option('lake', 'require_commit_message', false)",
            "closed",
        ),
        ("CREATE TABLE gloss.x AS SELECT 1 AS a", "kept_table"),
        ("COMMENT ON TABLE gloss.property IS 'x'", "kept_table"),
        ("DROP SCHEMA gloss CASCADE", "kept_table"),
        ("CREATE TEMP TABLE x AS SELECT 1 AS a", "outside_lake"),
        (
            "CREATE TABLE memory.main.x AS SELECT 1 AS a",
            "outside_lake",
        ),
    ] {
        let refused = lake_
            .call(agent(), None, statement, Some("r1"))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), Some(code), "{statement}: {refused}");
    }
    // the ledger's own rows are the server's, whoever asks
    let refused = lake_
        .call(person(), None, "DELETE FROM gloss.statement", Some("r1"))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Some("kept_table"));
    // a read that names the lake's schema for what follows is run
    lake_
        .call(
            agent(),
            None,
            "CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE SCHEMA s._checks",
            Some("r1"),
        )
        .await
        .unwrap();
    lake_
        .call(agent(), None, "USE lake.s; SELECT 1", None)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_property_is_declared_once_in_a_shape_that_is_json_and_reason_is_not_one() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_
        .call(agent(), None, DECLARE_P, Some("r1"))
        .await
        .unwrap();
    let twice = lake_
        .call(agent(), None, DECLARE_P, Some("r2"))
        .await
        .unwrap_err();
    assert_eq!(twice.code(), Some("property_declared_twice"));
    let reserved = lake_
        .call(
            agent(),
            None,
            "INSERT INTO gloss.property (name) VALUES ('reason')",
            Some("r3"),
        )
        .await
        .unwrap_err();
    assert_eq!(reserved.code(), Some("reserved_property"));
    let unshaped = lake_
        .call(
            agent(),
            None,
            "INSERT INTO gloss.property (name, shape) VALUES ('q', 'DOUBLE')",
            Some("r3"),
        )
        .await
        .unwrap_err();
    assert_eq!(unshaped.code(), Some("shape_not_json"));
    // the shape of a declared property is changed in place
    lake_
        .call(
            agent(),
            None,
            "UPDATE gloss.property SET shape = NULL WHERE name = 'p'",
            Some("r4"),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn a_time_with_its_zone_reads_as_text() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    let stamped = read(&lake_, "SELECT stated_at FROM gloss.property").await;
    assert!(
        stamped[0][0]
            .as_deref()
            .is_some_and(|t| t.starts_with("20"))
    );
}

#[tokio::test]
async fn a_fact_that_rests_on_a_persons_decision_names_it_and_counts_as_a_persons() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_.call(agent(), None, SETUP, Some("r1")).await.unwrap();
    lake_
        .call(
            agent(),
            None,
            &format!(
                r#"{DECLARE_P}
                   COMMENT ON COLUMN s.t.n IS '{{"p": {{"x": 48}}, "reason": "w1"}}';
                   INSERT INTO gloss.question (subjects, question) VALUES (['s.t.n'], 'q1');"#
            ),
            Some("r2"),
        )
        .await
        .unwrap();
    lake_
        .call(
            person(),
            None,
            "INSERT INTO gloss.decision (question_id, answer) SELECT id, '40' FROM gloss.question",
            Some("r3"),
        )
        .await
        .unwrap();
    let decision = read(&lake_, "SELECT id FROM gloss.decision").await[0][0]
        .clone()
        .unwrap();

    // a decision that does not exist is refused
    let unknown = lake_
        .call(
            agent(),
            None,
            r#"COMMENT ON COLUMN s.t.n IS '{"p": {"x": 40}, "reason": "w2", "decision": "none"}'"#,
            Some("r4"),
        )
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), Some("unknown_decision"));
    let several = lake_
        .call(
            agent(),
            None,
            r#"COMMENT ON COLUMN s.t.n IS '{"p": {"x": 40}, "reason": "w2", "decision": ["a", "b"]}'"#,
            Some("r4"),
        )
        .await
        .unwrap_err();
    assert_eq!(several.code(), Some("decision_not_one_id"));

    // the agent applies the decision: the ledger keeps which one
    lake_
        .call(
            agent(),
            None,
            &format!(
                r#"COMMENT ON COLUMN s.t.n IS '{{"p": {{"x": 40}}, "reason": "w2", "decision": "{decision}"}}'"#
            ),
            Some("r4"),
        )
        .await
        .unwrap();
    let who = read(
        &lake_,
        "SELECT s.actor_kind, d.actor_kind, d.actor FROM gloss.statement s          JOIN gloss.decision d ON d.id = s.decision_id WHERE s.key = 'p'",
    )
    .await;
    assert_eq!(who, vec![text(&["agent", "person", "p1"])]);

    // a value the person confirmed is stated again with the decision
    lake_
        .call(
            agent(),
            None,
            r#"COMMENT ON COLUMN s.t.a IS '{"p": {"x": 1}, "reason": "w5"}'"#,
            Some("r5"),
        )
        .await
        .unwrap();
    let confirmed = lake_
        .call(
            agent(),
            None,
            &format!(
                r#"COMMENT ON COLUMN s.t.a IS '{{"p": {{"x": 1}}, "reason": "w6", "decision": "{decision}"}}'"#
            ),
            Some("r6"),
        )
        .await
        .unwrap();
    assert_eq!(confirmed.stated, 1);
    let rests = read(
        &lake_,
        "SELECT decision_id IS NOT NULL FROM gloss.statement WHERE subject = 's.t.a' ORDER BY stated_at",
    )
    .await;
    assert_eq!(rests, vec![text(&["false"]), text(&["true"])]);

    // from then on the fact is a person's: an agent changes it only with a decision
    let refused = lake_
        .call(
            agent(),
            None,
            r#"COMMENT ON COLUMN s.t.n IS '{"p": {"x": 48}, "reason": "w3"}'"#,
            Some("r5"),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Some("stated_by_a_person"));
}

#[tokio::test]
async fn a_replaced_view_or_table_keeps_its_comments_unless_the_call_writes_or_removes_them() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_.call(agent(), None, SETUP, Some("r1")).await.unwrap();
    lake_
        .call(
            agent(),
            None,
            &format!(
                r#"{DECLARE_P}
                   CREATE VIEW s.v AS SELECT a, n FROM s.t;
                   COMMENT ON VIEW s.v IS '{{"p": {{"x": 1}}, "reason": "w1"}}';
                   COMMENT ON COLUMN s.v.n IS '{{"p": {{"x": 2}}, "reason": "w2"}}';
                   COMMENT ON COLUMN s.v.a IS '{{"p": {{"x": 3}}, "reason": "w3"}}';
                   COMMENT ON COLUMN s.t.n IS '{{"p": {{"x": 4}}, "reason": "w4"}}';"#
            ),
            Some("r2"),
        )
        .await
        .unwrap();
    // the view replaced without its column `a`, the table replaced whole: the
    // comments of what is still there carry over and state nothing new
    let replaced = lake_
        .call(
            agent(),
            None,
            "CREATE OR REPLACE VIEW s.v AS SELECT n, n * 2 AS m FROM s.t; \
             CREATE OR REPLACE TABLE s.t AS SELECT * FROM (VALUES (1, 5.0)) v(a, n);",
            Some("r3"),
        )
        .await
        .unwrap();
    assert_eq!(replaced.carried_over, 3);
    // only the fact on the column that is gone was withdrawn
    assert_eq!(replaced.stated, 1);
    let live = read(
        &lake_,
        "SELECT subject FROM (SELECT subject, value, row_number() OVER (PARTITION BY subject ORDER BY stated_at DESC) AS i \
         FROM gloss.statement WHERE schema_name = 's') WHERE i = 1 AND value IS NOT NULL ORDER BY subject",
    )
    .await;
    assert_eq!(
        live,
        vec![text(&["s.t.n"]), text(&["s.v"]), text(&["s.v.n"])]
    );
    // a comment the call writes itself wins; one it removes stays removed
    let rewritten = lake_
        .call(
            agent(),
            None,
            r#"CREATE OR REPLACE VIEW s.v AS SELECT n FROM s.t;
               COMMENT ON VIEW s.v IS '{"p": {"x": 9}, "reason": "w5"}';
               COMMENT ON COLUMN s.t.n IS NULL;"#,
            Some("r4"),
        )
        .await
        .unwrap();
    assert_eq!(rewritten.carried_over, 1);
    let value = read(
        &lake_,
        "SELECT gloss.fact('s.v', 'p')->>'x', gloss.fact('s.t.n', 'p') IS NULL",
    )
    .await;
    assert_eq!(value[0], text(&["9", "true"]));
}

#[tokio::test]
async fn a_write_stores_the_measures_of_each_column_and_names_those_it_moved() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    let first = lake_.call(agent(), None, SETUP, Some("r1")).await.unwrap();
    // nothing to compare the first measurement of a table with, and
    // the lake's own reads are not measured
    assert!(first.moved.is_empty());
    let stored = read(
        &lake_,
        "SELECT subject, measure, value::BIGINT FROM gloss.measurement \
         WHERE schema_name = 's' ORDER BY ALL",
    )
    .await;
    assert_eq!(
        stored,
        vec![
            text(&["s.t", "row_count", "2"]),
            text(&["s.t.a", "distinct_values", "2"]),
            text(&["s.t.a", "max", "2"]),
            text(&["s.t.a", "min", "1"]),
            text(&["s.t.a", "null_values", "0"]),
            text(&["s.t.a", "sum", "3"]),
            text(&["s.t.n", "distinct_values", "2"]),
            text(&["s.t.n", "max", "96"]),
            text(&["s.t.n", "min", "2"]),
            text(&["s.t.n", "null_values", "0"]),
            text(&["s.t.n", "sum", "98"]),
        ]
    );
    let second = lake_
        .call(
            agent(),
            None,
            "UPDATE s.t SET n = NULL WHERE a = 2",
            Some("r2"),
        )
        .await
        .unwrap();
    let moved: Vec<(&str, &str, Option<f64>, Option<f64>)> = second
        .moved
        .iter()
        .map(|m| (m.subject.as_str(), m.measure.as_str(), m.before, m.now))
        .collect();
    // the column is no longer filled in every row: one candidate for a
    // key fewer, counted on the measures this call stored
    assert_eq!(
        moved,
        vec![
            ("s.t.n", "distinct_values", Some(2.0), Some(1.0)),
            ("s.t.n", "max", Some(96.0), Some(2.0)),
            ("s.t.n", "null_values", Some(0.0), Some(1.0)),
            ("s.t.n", "sum", Some(98.0), Some(2.0)),
        ]
    );
    // a write that moves nothing names nothing
    let third = lake_
        .call(agent(), None, "CREATE SCHEMA s2", Some("r3"))
        .await
        .unwrap();
    assert!(third.moved.is_empty());
}

#[tokio::test]
async fn a_fact_joins_the_drift_of_the_write_that_stated_it_and_a_check_is_not_measured() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_.call(agent(), None, SETUP, Some("r1")).await.unwrap();
    lake_
        .call(agent(), None, DECLARE_P, Some("r2"))
        .await
        .unwrap();
    lake_
        .call(
            agent(),
            None,
            r#"COMMENT ON COLUMN s.t.n IS '{"p":{"x":1.0},"reason":"w1"}';
               CREATE VIEW s.v AS SELECT a, n * (gloss.fact('s.t.n', 'p')->>'x')::DOUBLE AS n FROM s.t;
               CREATE VIEW s._checks.c AS SELECT * FROM s.v WHERE n < 0;
               COMMENT ON VIEW s._checks.c IS '{"check":{"rule":"c1","severity":"major"},"reason":"w2"}'"#,
            Some("r3"),
        )
        .await
        .unwrap();
    let restated = lake_
        .call(
            agent(),
            None,
            r#"COMMENT ON COLUMN s.t.n IS '{"p":{"x":0.5},"reason":"w3"}'"#,
            Some("r4"),
        )
        .await
        .unwrap();
    let snapshot = restated.snapshot.unwrap();
    let joined = read(
        &lake_,
        &format!(
            "SELECT s.subject, s.reason, d.subject, d.measure, d.before::BIGINT, d.value::BIGINT \
             FROM gloss.statement s JOIN gloss.drift d ON d.snapshot_id = s.snapshot_id \
             WHERE s.snapshot_id = {snapshot} AND d.measure = 'sum'"
        ),
    )
    .await;
    assert_eq!(
        joined,
        vec![text(&["s.t.n", "w3", "s.v.n", "sum", "98", "49"])]
    );
    let checks = read(
        &lake_,
        "SELECT count(*) FROM gloss.measurement WHERE subject LIKE 's._checks.c%'",
    )
    .await;
    assert_eq!(checks[0], text(&["0"]));
}

#[tokio::test]
async fn a_target_is_a_check_that_reads_a_measure_of_the_write_it_follows() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_.call(agent(), None, SETUP, Some("r1")).await.unwrap();
    let set = lake_
        .call(
            agent(),
            None,
            r#"CREATE VIEW s._checks.c AS SELECT gloss.measured('s.t.n', 'null_values') AS n
                 WHERE gloss.measured('s.t.n', 'null_values') > 0;
               COMMENT ON VIEW s._checks.c IS '{"check":{"rule":"c1","severity":"major"},"reason":"w1"}';
               CREATE VIEW s._checks.d AS SELECT * FROM gloss.drift WHERE measure = 'row_count' AND subject LIKE 's.%';
               COMMENT ON VIEW s._checks.d IS '{"check":{"rule":"c2","severity":"major"},"reason":"w2"}'"#,
            Some("r2"),
        )
        .await
        .unwrap();
    assert!(ran(&set).iter().all(|c| c.broken_rows == Some(0)));
    let missed = lake_
        .call(
            agent(),
            None,
            "UPDATE s.t SET n = NULL WHERE a = 2; INSERT INTO s.t VALUES (3, 1.0)",
            Some("r3"),
        )
        .await
        .unwrap();
    let broken: Vec<(&str, Option<u64>)> = ran(&missed)
        .iter()
        .map(|c| (c.view.as_str(), c.broken_rows))
        .collect();
    assert_eq!(
        broken,
        vec![("s._checks.c", Some(1)), ("s._checks.d", Some(1))]
    );
}

/// Subject, measure, part, the value before and now.
type MovedRow = (String, String, String, Option<f64>, Option<f64>);

/// What moved in a call, of the measures named.
fn moved(called: &Called, measures: &[&str]) -> Vec<MovedRow> {
    called
        .moved
        .iter()
        .filter(|m| measures.contains(&m.measure.as_str()))
        .map(|m| {
            (
                m.subject.clone(),
                m.measure.clone(),
                m.part.clone(),
                m.before,
                m.now,
            )
        })
        .collect()
}

const CODES: &str = "CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE SCHEMA s._checks; \
    CREATE TABLE s.t AS SELECT * FROM (VALUES (1, 'x'), (2, 'x'), (3, 'y')) v(a, c);";

#[tokio::test]
async fn a_measure_is_a_view_that_returns_values_and_its_parts_drift_one_by_one() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_.call(agent(), None, CODES, Some("r1")).await.unwrap();

    // a measure returns `value`
    let refused = lake_
        .call(
            agent(),
            None,
            r#"CREATE VIEW s.m AS SELECT c AS part, count(*) AS n FROM s.t GROUP BY c;
               COMMENT ON VIEW s.m IS '{"measure":{"of":"s.t.c"},"reason":"w1"}'"#,
            Some("r2"),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Some("measure_without_value"));

    lake_
        .call(
            agent(),
            None,
            r#"CREATE VIEW s.m AS SELECT c AS part, count(*) AS value FROM s.t GROUP BY c;
               COMMENT ON VIEW s.m IS '{"measure":{"of":"s.t.c"},"reason":"w1"}'"#,
            Some("r2"),
        )
        .await
        .unwrap();
    // the same number of codes, mapped differently: the measures every
    // column gets do not move, the agent's does
    let remapped = lake_
        .call(
            agent(),
            None,
            "UPDATE s.t SET c = 'z' WHERE c = 'y'; UPDATE s.t SET c = 'z' WHERE a = 2",
            Some("r3"),
        )
        .await
        .unwrap();
    assert!(moved(&remapped, &["null_values", "distinct_values", "row_count"]).is_empty());
    assert_eq!(
        moved(&remapped, &["s.m"]),
        vec![
            (
                "s.t.c".into(),
                "s.m".into(),
                "x".into(),
                Some(2.0),
                Some(1.0)
            ),
            ("s.t.c".into(), "s.m".into(), "y".into(), Some(1.0), None),
            ("s.t.c".into(), "s.m".into(), "z".into(), None, Some(2.0)),
        ]
    );
    // the newest value of one part, for a check to read
    let part = read(&lake_, "SELECT gloss.measured('s.t.c', 's.m', 'z')::BIGINT").await;
    assert_eq!(part[0], text(&["2"]));
    // the measure itself is not measured as a table
    let own = read(
        &lake_,
        "SELECT count(*) FROM gloss.measurement WHERE subject LIKE 's.m%'",
    )
    .await;
    assert_eq!(own[0], text(&["0"]));
}

#[tokio::test]
async fn what_a_decision_moved_is_read_by_the_decision() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_.call(agent(), None, SETUP, Some("r1")).await.unwrap();
    lake_
        .call(
            agent(),
            None,
            &format!(
                r#"{DECLARE_P}
                   COMMENT ON COLUMN s.t.n IS '{{"p": {{"x": 1.0}}, "reason": "w1"}}';
                   CREATE VIEW s.v AS SELECT a, n * (gloss.fact('s.t.n', 'p')->>'x')::DOUBLE AS n FROM s.t;
                   INSERT INTO gloss.question (subjects, question) VALUES (['s.t.n'], 'q1');"#
            ),
            Some("r2"),
        )
        .await
        .unwrap();
    lake_
        .call(
            person(),
            None,
            "INSERT INTO gloss.decision (question_id, answer) SELECT id, 'd1' FROM gloss.question",
            Some("r3"),
        )
        .await
        .unwrap();
    let decision = read(&lake_, "SELECT id FROM gloss.decision").await[0][0]
        .clone()
        .unwrap();
    lake_
        .call(
            agent(),
            None,
            &format!(
                r#"COMMENT ON COLUMN s.t.n IS '{{"p": {{"x": 0.5}}, "reason": "w3", "decision": "{decision}"}}'"#
            ),
            Some("r4"),
        )
        .await
        .unwrap();
    let effect = read(
        &lake_,
        &format!(
            "SELECT subject, measure, before::BIGINT, value::BIGINT FROM gloss.decision_effect \
             WHERE decision_id = '{decision}' AND measure = 'sum' ORDER BY ALL"
        ),
    )
    .await;
    assert_eq!(
        effect,
        vec![vec![
            Some("s.v.n".into()),
            Some("sum".into()),
            Some("98".into()),
            Some("49".into())
        ],]
    );
}

/// The rows of a table or a view, in the order of its first column.
async fn rows_of(lake_: &Lake, object: &str) -> Vec<Vec<Option<String>>> {
    read(lake_, &format!("SELECT * FROM {object} ORDER BY 1")).await
}

const KEPT: &str = r#"CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE SCHEMA s._checks;
    CREATE TABLE s.t AS SELECT * FROM (VALUES (1, 2.0, 'x'), (2, 96.0, 'y'), (3, 5.0, 'z')) v(a, n, c);
    CREATE VIEW s._build.v AS SELECT a, n * 2 AS m, c FROM s.t WHERE a < 10;
    COMMENT ON VIEW s._build.v IS '{"table": "s.r", "key": ["a"], "reason": "w1"}';"#;

#[tokio::test]
async fn a_kept_table_holds_its_views_rows_and_follows_them_row_by_row() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    let made = lake_.call(agent(), None, KEPT, Some("r1")).await.unwrap();
    assert_eq!(made.brought.len(), 1);
    assert!(made.brought[0].created);
    assert_eq!(
        rows_of(&lake_, "s.r").await,
        rows_of(&lake_, "s._build.v").await
    );
    let id = read(
        &lake_,
        "SELECT table_oid FROM duckdb_tables() WHERE schema_name = 's' AND table_name = 'r'",
    )
    .await;

    // one value changes, one row goes, one comes: the table takes
    // exactly that, in the snapshot of the call that caused it
    let before = read(&lake_, "SELECT max(snapshot_id) FROM lake.snapshots()").await[0][0]
        .clone()
        .unwrap();
    let changed = lake_
        .call(
            agent(),
            None,
            "UPDATE s.t SET n = 3.0 WHERE a = 1; DELETE FROM s.t WHERE a = 2; \
             INSERT INTO s.t VALUES (4, 1.0, 'w')",
            Some("r2"),
        )
        .await
        .unwrap();
    assert_eq!(
        changed.snapshot.map(|s| s.to_string()),
        Some((before.parse::<i64>().unwrap() + 1).to_string()),
        "one call, one snapshot"
    );
    let brought = &changed.brought[0];
    assert_eq!(
        (
            brought.created,
            brought.whole,
            brought.deleted,
            brought.updated,
            brought.inserted
        ),
        (false, false, 1, 1, 1)
    );
    assert_eq!(
        rows_of(&lake_, "s.r").await,
        rows_of(&lake_, "s._build.v").await
    );
    // the answer names what the snapshot changed, from the change feed
    let fed = changed
        .changed
        .iter()
        .find(|c| c.table == "s.r")
        .expect("the kept table is in the answer");
    assert_eq!((fed.inserted, fed.deleted, fed.updated), (1, 1, 1));
    assert_eq!(fed.values, vec![("m".to_string(), 1)]);
    // the table as it was is still read at the snapshot before
    let was = read(
        &lake_,
        &format!("SELECT m FROM s.r AT (VERSION => {before}) WHERE a = 1"),
    )
    .await;
    assert_eq!(was[0][0].as_deref(), Some("4.0"));

    // a write that changes nothing the view returns leaves the table alone
    let idle = lake_
        .call(
            agent(),
            None,
            "UPDATE s.t SET c = c WHERE a = 99",
            Some("r3"),
        )
        .await
        .unwrap();
    assert!(
        idle.brought
            .iter()
            .all(|b| b.deleted + b.updated + b.inserted == 0)
    );
    assert!(idle.changed.iter().all(|c| c.table != "s.r"));

    // the view changes its columns: the table follows and stays the
    // same object, so its history stays
    lake_
        .call(
            agent(),
            None,
            "CREATE OR REPLACE VIEW s._build.v AS SELECT a, (n * 2)::VARCHAR AS m, a + 1 AS z FROM s.t",
            Some("r4"),
        )
        .await
        .unwrap();
    assert_eq!(
        read(&lake_, "SELECT a, m, z FROM s.r ORDER BY 1").await,
        read(&lake_, "SELECT a, m, z FROM s._build.v ORDER BY 1").await
    );
    assert_eq!(
        read(
            &lake_,
            "SELECT table_oid FROM duckdb_tables() WHERE schema_name = 's' AND table_name = 'r'"
        )
        .await,
        id
    );
}

#[tokio::test]
async fn a_kept_table_is_the_servers_to_write_and_equals_its_query_or_the_call_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_.call(agent(), None, KEPT, Some("r1")).await.unwrap();
    for (statement, code) in [
        ("DELETE FROM s.r", "result_table"),
        ("DROP TABLE s.r", "result_table"),
        // the view could no longer be read
        ("ALTER TABLE s.t DROP COLUMN n", "result_failed"),
        // two rows of the view would share their key
        ("INSERT INTO s.t VALUES (1, 7.0, 'x')", "key_not_unique"),
        (
            r#"COMMENT ON VIEW s._build.v IS '{"table": "s.t", "reason": "w2"}'"#,
            "table_exists",
        ),
        (
            r#"COMMENT ON VIEW s._build.v IS '{"table": "s.r", "check": {"rule": "k", "severity": "major"}, "reason": "w2"}'"#,
            "kept_two_ways",
        ),
        (
            r#"COMMENT ON VIEW s._build.v IS '{"load": "x", "reason": "w2"}'"#,
            "load_without_table",
        ),
    ] {
        let refused = lake_
            .call(agent(), None, statement, Some("r2"))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), Some(code), "{statement}: {refused}");
    }
    // nothing of the refused calls is in the lake
    assert_eq!(rows_of(&lake_, "s.r").await.len(), 3);
    assert_eq!(rows_of(&lake_, "s.t").await.len(), 3);

    // without a key the table is written whole, and only when its rows differ
    lake_
        .call(
            agent(),
            None,
            r#"CREATE VIEW s._build.w AS SELECT c, n FROM s.t;
               COMMENT ON VIEW s._build.w IS '{"table": "s.q", "reason": "w3"}'"#,
            Some("r3"),
        )
        .await
        .unwrap();
    let whole = lake_
        .call(
            agent(),
            None,
            "UPDATE s.t SET n = 0 WHERE a = 3",
            Some("r4"),
        )
        .await
        .unwrap();
    let q = whole.brought.iter().find(|b| b.table == "s.q").unwrap();
    assert_eq!((q.whole, q.deleted, q.inserted), (true, 3, 3));
    assert_eq!(
        rows_of(&lake_, "s.q").await,
        rows_of(&lake_, "s._build.w").await
    );
    let same = lake_
        .call(
            agent(),
            None,
            "UPDATE s.t SET a = a WHERE a = 3",
            Some("r5"),
        )
        .await
        .unwrap();
    let q = same.brought.iter().find(|b| b.table == "s.q").unwrap();
    assert_eq!((q.deleted, q.inserted), (0, 0));
}

/// The edges the ledger holds for one subject: role, kind, source, key.
async fn edges(lake_: &Lake, subject: &str) -> Vec<Vec<Option<String>>> {
    read(
        lake_,
        &format!(
            "SELECT role, source_kind, source, source_key FROM gloss.lineage \
             WHERE subject = '{subject}' ORDER BY ALL"
        ),
    )
    .await
}

fn edge(role: &str, kind: &str, source: &str, key: Option<&str>) -> Vec<Option<String>> {
    vec![
        Some(role.into()),
        Some(kind.into()),
        Some(source.into()),
        key.map(Into::into),
    ]
}

#[tokio::test]
async fn what_is_in_a_column_is_in_the_ledger_and_decides_what_a_call_brings_up_to_date() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_
        .call(
            agent(),
            None,
            &format!(
                r#"CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE SCHEMA s._checks;
                   CREATE TABLE s.t AS SELECT * FROM (VALUES (1, 2.0), (2, 96.0)) v(a, n);
                   CREATE TABLE s.u AS SELECT * FROM (VALUES (1, 'k'), (2, 'l')) v(a, d);
                   CREATE TABLE s.k AS SELECT a, n + 1 AS o FROM s.t WHERE n > 0;
                   {DECLARE_P}
                   COMMENT ON COLUMN s.t.n IS '{{"p": {{"x": 2}}, "reason": "w1"}}';
                   CREATE VIEW s.v1 AS SELECT a, n * (gloss.fact('s.t.n', 'p')->>'x')::DOUBLE AS m FROM s.t;
                   CREATE VIEW s._build.v2 AS SELECT v.a, v.m, u.d FROM s.v1 v JOIN s.u u USING (a);
                   COMMENT ON VIEW s._build.v2 IS '{{"table": "s.r", "key": ["a"], "reason": "w2"}}';
                   CREATE VIEW s._checks.c1 AS SELECT * FROM s.r WHERE m > 100;
                   COMMENT ON VIEW s._checks.c1 IS '{{"check": {{"rule": "k1", "severity": "major"}}, "reason": "w3"}}';
                   CREATE VIEW s._checks.c2 AS SELECT * FROM s.u WHERE d IS NULL;
                   COMMENT ON VIEW s._checks.c2 IS '{{"check": {{"rule": "k2", "severity": "major"}}, "reason": "w4"}}';"#
            ),
            Some("r1"),
        )
        .await
        .unwrap();
    // a column of the kept table names the column and the fact in it,
    // through the view its view reads; the join decides its rows
    assert_eq!(
        edges(&lake_, "s.r.m").await,
        vec![
            edge("value", "column", "s.t.n", None),
            edge("value", "fact", "s.t.n", Some("p")),
        ]
    );
    assert_eq!(
        edges(&lake_, "s.r.d").await,
        vec![edge("value", "column", "s.u.d", None)]
    );
    assert_eq!(
        edges(&lake_, "s.r").await,
        vec![
            edge("rows", "column", "s.t.a", None),
            edge("rows", "column", "s.u.a", None),
            edge("rows", "query", "s._build.v2", None),
        ]
    );
    // the view names the view it reads
    assert_eq!(
        edges(&lake_, "s._build.v2").await,
        vec![edge("value", "view", "s.v1", None)]
    );
    // a table a statement filled has that statement's lineage
    assert_eq!(
        edges(&lake_, "s.k.o").await,
        vec![edge("value", "column", "s.t.n", None)]
    );
    assert_eq!(
        edges(&lake_, "s.k").await,
        vec![edge("rows", "column", "s.t.n", None)]
    );

    // the fact changes: the kept table follows, and of the two checks
    // the one that reads it is run again
    let restated = lake_
        .call(
            agent(),
            None,
            r#"COMMENT ON COLUMN s.t.n IS '{"p": {"x": 3}, "reason": "w5"}'"#,
            Some("r2"),
        )
        .await
        .unwrap();
    assert_eq!(restated.brought.len(), 1);
    assert_eq!(restated.brought[0].updated, 2);
    assert_eq!(
        ran(&restated)
            .iter()
            .map(|c| c.view.as_str())
            .collect::<Vec<_>>(),
        vec!["s._checks.c1"]
    );
    assert_eq!(ran(&restated)[0].broken_rows, Some(1));
    assert_eq!(
        read(&lake_, "SELECT m FROM s.r ORDER BY a").await,
        vec![text(&["6.0"]), text(&["288.0"])]
    );

    // a view the kept view reads is replaced: the lineage and the table follow
    lake_
        .call(
            agent(),
            None,
            "CREATE OR REPLACE VIEW s.v1 AS SELECT a, n + a AS m FROM s.t",
            Some("r3"),
        )
        .await
        .unwrap();
    assert_eq!(
        edges(&lake_, "s.r.m").await,
        vec![
            edge("value", "column", "s.t.a", None),
            edge("value", "column", "s.t.n", None),
        ]
    );
    assert_eq!(
        read(&lake_, "SELECT m FROM s.r ORDER BY a").await,
        vec![text(&["3.0"]), text(&["98.0"])]
    );

    // a dropped view takes its edges with it
    lake_
        .call(
            agent(),
            None,
            "DROP VIEW s._checks.c1; DROP VIEW s._checks.c2",
            Some("r4"),
        )
        .await
        .unwrap();
    assert!(
        read(
            &lake_,
            "SELECT 1 FROM gloss.lineage WHERE query IN ('s._checks.c1', 's._checks.c2')"
        )
        .await
        .is_empty()
    );
}

#[tokio::test]
async fn a_file_is_read_by_a_load_under_its_source_and_a_reload_shows_what_the_source_changed() {
    let dir = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let file = files.path().join("f.csv");
    std::fs::write(&file, "a,c\n1,x\n2,y\n3,z\n").unwrap();
    let (file, location) = (
        file.display().to_string(),
        files.path().display().to_string(),
    );
    let lake_ = open(dir.path()).await;
    lake_
        .call(
            agent(),
            None,
            "CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE SCHEMA s._checks",
            Some("r1"),
        )
        .await
        .unwrap();
    let load = format!(
        r#"CREATE VIEW s._build.l AS SELECT a, c FROM read_csv('{file}', delim = ',', quote = '', header = true);
           COMMENT ON VIEW s._build.l IS '{{"load": "s", "table": "s.t", "key": ["a"], "reason": "w1"}}';"#
    );
    // a file is read by a load, under the location of a declared source
    for (statements, code) in [
        (
            format!("SELECT * FROM read_csv('{file}')"),
            "file_outside_load",
        ),
        (format!("SELECT * FROM '{file}'"), "not_planned"),
        (
            format!("CREATE TABLE s.x AS SELECT * FROM read_csv('{file}')"),
            "not_planned",
        ),
        (
            format!("CREATE VIEW s._build.l AS SELECT a, c FROM read_csv('{file}')"),
            "file_outside_load",
        ),
        (load.clone(), "unknown_source"),
        (
            format!(
                "INSERT INTO gloss.source (name, location) VALUES ('s', '{location}/elsewhere'); {load}"
            ),
            "file_outside_source",
        ),
    ] {
        let refused = lake_
            .call(agent(), None, &statements, Some("r2"))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), Some(code), "{statements}: {refused}");
    }
    let loaded = lake_
        .call(
            agent(),
            None,
            &format!(
                "INSERT INTO gloss.source (name, location) VALUES ('s', '{location}'); {load}"
            ),
            Some("r3"),
        )
        .await
        .unwrap();
    assert!(loaded.brought[0].created);
    assert_eq!(rows_of(&lake_, "s.t").await.len(), 3);
    assert_eq!(
        edges(&lake_, "s._build.l").await,
        vec![edge("value", "file", &file, None)]
    );

    // the source changes: nothing in the lake does until a load is asked for
    std::fs::write(&file, "a,c\n1,x\n3,q\n4,w\n").unwrap();
    let other = lake_
        .call(
            agent(),
            None,
            "CREATE TABLE s.o AS SELECT 1 AS a",
            Some("r4"),
        )
        .await
        .unwrap();
    assert!(other.brought.is_empty());
    assert_eq!(rows_of(&lake_, "s.t").await.len(), 3);

    // the load asked for: the row the source deleted, the value it
    // changed and the row it added are what the snapshot changed
    let again = lake_
        .call(
            agent(),
            None,
            "INSERT INTO gloss.load (query) VALUES ('s._build.l')",
            Some("r5"),
        )
        .await
        .unwrap();
    let fed = again.changed.iter().find(|c| c.table == "s.t").unwrap();
    assert_eq!((fed.inserted, fed.deleted, fed.updated), (1, 1, 1));
    assert_eq!(fed.values, vec![("c".to_string(), 1)]);
    assert_eq!(
        rows_of(&lake_, "s.t").await,
        vec![text(&["1", "x"]), text(&["3", "q"]), text(&["4", "w"])]
    );
    let asked = read(&lake_, "SELECT query, actor FROM gloss.load").await;
    assert_eq!(asked, vec![text(&["s._build.l", "a1"])]);

    // a load asked for again with nothing new at the source changes no row
    let idle = lake_
        .call(
            agent(),
            None,
            "INSERT INTO gloss.load (query) VALUES ('s._build.l')",
            Some("r6"),
        )
        .await
        .unwrap();
    assert!(idle.changed.iter().all(|c| c.table != "s.t"));
    let refused = lake_
        .call(
            agent(),
            None,
            "INSERT INTO gloss.load (query) VALUES ('s.nope')",
            Some("r7"),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Some("unknown_load"));
}

#[tokio::test]
async fn a_macro_a_view_calls_is_in_its_lineage_and_a_change_to_one_reaches_only_such_views() {
    let dir = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let file = files.path().join("f.csv");
    std::fs::write(&file, "a,c\n1,x\n2,y\n").unwrap();
    let (file, location) = (
        file.display().to_string(),
        files.path().display().to_string(),
    );
    let lake_ = open(dir.path()).await;
    lake_
        .call(
            agent(),
            None,
            &format!(
                r#"CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE SCHEMA s._checks;
                   INSERT INTO gloss.source (name, location) VALUES ('s', '{location}');
                   CREATE VIEW s._build.l AS SELECT a, c FROM read_csv('{file}');
                   COMMENT ON VIEW s._build.l IS '{{"load": "s", "table": "s.t", "key": ["a"], "reason": "w1"}}';
                   CREATE MACRO s.m(x) AS x + 1;
                   CREATE VIEW s._build.v AS SELECT a, s.m(a) AS b FROM s.t;
                   COMMENT ON VIEW s._build.v IS '{{"table": "s.r", "key": ["a"], "reason": "w2"}}';"#
            ),
            Some("r1"),
        )
        .await
        .unwrap();
    assert!(
        edges(&lake_, "s._build.v")
            .await
            .contains(&edge("value", "macro", "s.m", None))
    );
    assert_eq!(
        edges(&lake_, "s.r.b").await,
        vec![edge("value", "column", "s.t.a", None)]
    );

    // the file changes; a macro changes: the view that calls it is
    // brought up to date, the load is not read again
    std::fs::write(&file, "a,c\n1,x\n").unwrap();
    let changed = lake_
        .call(
            agent(),
            None,
            "CREATE OR REPLACE MACRO s.m(x) AS x + 10",
            Some("r2"),
        )
        .await
        .unwrap();
    let brought: Vec<&str> = changed.brought.iter().map(|b| b.table.as_str()).collect();
    assert_eq!(brought, vec!["s.r"]);
    assert_eq!(changed.brought[0].updated, 2);
    assert_eq!(rows_of(&lake_, "s.t").await.len(), 2);
    assert!(
        edges(&lake_, "s._build.v")
            .await
            .contains(&edge("value", "macro", "s.m", None))
    );
}

#[tokio::test]
async fn a_list_unnested_in_a_subquery_is_read_down_to_columns_and_a_dropped_table_leaves_no_lineage()
 {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_
        .call(
            agent(),
            None,
            "CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE SCHEMA s._checks; \
             CREATE TABLE s.t AS SELECT 1 AS a, [{'k': 'x', 'v': 5}] AS l, 'x' AS q; \
             CREATE TABLE s.r AS SELECT a FROM s.t;",
            Some("r1"),
        )
        .await
        .unwrap();
    assert!(!edges(&lake_, "s.r.a").await.is_empty());
    lake_
        .call(
            agent(),
            None,
            r#"DROP TABLE s.r;
               CREATE VIEW s._build.v AS SELECT a, (SELECT e.i.v FROM unnest(l) AS e(i) WHERE e.i.k = q) AS b FROM s.t;
               COMMENT ON VIEW s._build.v IS '{"table": "s.r", "key": ["a"], "reason": "w1"}';
               CREATE VIEW s.f AS SELECT x.a, y.q FROM s.t x FULL JOIN s.t y ON x.a = y.a;"#,
            Some("r2"),
        )
        .await
        .unwrap();
    assert_eq!(rows_of(&lake_, "s.r").await, vec![text(&["1", "5"])]);
    assert_eq!(
        edges(&lake_, "s.r.a").await,
        vec![edge("value", "column", "s.t.a", None)]
    );
    assert_eq!(
        edges(&lake_, "s.r.b").await,
        vec![
            edge("value", "column", "s.t.l", None),
            edge("value", "column", "s.t.q", None)
        ]
    );
    let unread = read(
        &lake_,
        "SELECT subject || ': ' || source FROM gloss.lineage WHERE source_kind = 'unread'",
    )
    .await;
    assert_eq!(unread, Vec::<Vec<Option<String>>>::new());
}

#[tokio::test]
async fn kept_tables_that_read_each_other_are_brought_up_to_date_in_their_order() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    // stated last to first: the order comes from what each reads
    let made = lake_
        .call(
            agent(),
            None,
            r#"CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE SCHEMA s._checks;
               CREATE TABLE s.t AS SELECT * FROM (VALUES (1, 2), (2, 3)) v(a, n);
               CREATE VIEW s._build.v1 AS SELECT a, n * 2 AS m FROM s.t;
               COMMENT ON VIEW s._build.v1 IS '{"table": "s.r1", "key": ["a"], "reason": "w1"}';"#,
            Some("r1"),
        )
        .await
        .unwrap();
    assert_eq!(made.brought.len(), 1);
    lake_
        .call(
            agent(),
            None,
            r#"CREATE VIEW s._build.v3 AS SELECT sum(m) AS total FROM s.r1;
               COMMENT ON VIEW s._build.v3 IS '{"table": "s.r3", "reason": "w3"}';"#,
            Some("r2"),
        )
        .await
        .unwrap();
    let changed = lake_
        .call(
            agent(),
            None,
            "UPDATE s.t SET n = 10 WHERE a = 1",
            Some("r3"),
        )
        .await
        .unwrap();
    assert_eq!(
        changed
            .brought
            .iter()
            .map(|b| b.table.as_str())
            .collect::<Vec<_>>(),
        vec!["s.r1", "s.r3"]
    );
    assert_eq!(
        read(&lake_, "SELECT total FROM s.r3").await,
        vec![text(&["26"])]
    );
}

#[tokio::test]
async fn two_calls_at_once_that_declare_the_same_property_do_not_both_pass() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = std::sync::Arc::new(open(dir.path()).await);
    let calls: Vec<_> = (0..6)
        .map(|_| {
            let lake_ = std::sync::Arc::clone(&lake_);
            tokio::spawn(async move { lake_.call(agent(), None, DECLARE_P, Some("r1")).await })
        })
        .collect();
    let mut passed = 0;
    for call in calls {
        match call.await.unwrap() {
            Ok(_) => passed += 1,
            Err(refused) => assert_eq!(refused.code(), Some("property_declared_twice")),
        }
    }
    assert_eq!(passed, 1);
    assert_eq!(
        read(
            &lake_,
            "SELECT count(*) FROM gloss.property WHERE name = 'p'"
        )
        .await,
        vec![text(&["1"])]
    );
}

#[tokio::test]
async fn every_table_function_of_the_engine_is_one_a_query_may_call_a_file_reader_or_closed() {
    use glossdb_core::admit::{CLOSED, FILES, reads};
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    let functions = read(
        &lake_,
        "SELECT DISTINCT function_name FROM duckdb_functions() \
         WHERE function_type IN ('table', 'table_macro') ORDER BY 1",
    )
    .await;
    assert!(functions.len() > 50);
    let unknown: Vec<String> = functions
        .into_iter()
        .filter_map(|row| row.into_iter().next().flatten())
        .filter(|f| !reads(f) && !FILES.contains(&f.as_str()) && !CLOSED.contains(&f.as_str()))
        .collect();
    assert!(unknown.is_empty(), "not classified: {unknown:?}");
}

#[tokio::test]
async fn a_check_that_fails_when_it_runs_is_stored_with_its_error_and_the_call_commits() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_
        .call(
            agent(),
            None,
            "CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE SCHEMA s._checks; CREATE TABLE s.t AS SELECT * FROM (VALUES ('1'), ('x')) v(c);",
            Some("r1"),
        )
        .await
        .unwrap();
    let called = lake_
        .call(
            agent(),
            None,
            r#"CREATE VIEW s._checks.c AS SELECT * FROM s.t WHERE c::INT > 5;
               COMMENT ON VIEW s._checks.c IS '{"check": {"rule": "k1", "severity": "major"}, "reason": "w1"}';
               CREATE VIEW s._checks.d AS SELECT * FROM s.t WHERE c = 'x';
               COMMENT ON VIEW s._checks.d IS '{"check": {"rule": "k2", "severity": "major"}, "reason": "w1"}';"#,
            Some("r2"),
        )
        .await
        .unwrap();
    assert_eq!(ran(&called).len(), 2);
    let state = read(
        &lake_,
        "SELECT check_view, broken_rows, error IS NOT NULL FROM gloss.check_state \
         WHERE check_view LIKE 's.%' ORDER BY 1",
    )
    .await;
    assert_eq!(state[0][2], Some("true".to_string()));
    assert_eq!(state[1][..2], text(&["s._checks.d", "1"])[..]);
    // the write is one snapshot; its results follow in one of their
    // own, which the lake marks, and each result names the write
    let write = called.snapshot.unwrap();
    let after = read(
        &lake_,
        &format!(
            "SELECT snapshot_id - {write}, author, commit_extra_info::JSON->>'results_of' \
             FROM lake.snapshots() WHERE snapshot_id > {write}"
        ),
    )
    .await;
    assert_eq!(
        after,
        vec![vec![
            Some("1".to_string()),
            Some("server:glossdb".to_string()),
            Some(write.to_string())
        ]]
    );
    let named = read(
        &lake_,
        "SELECT DISTINCT snapshot_id FROM gloss.check_result WHERE check_view LIKE 's.%'",
    )
    .await;
    assert_eq!(named, vec![vec![Some(write.to_string())]]);
    assert_eq!(called.unmeasured, None);
}

/// A write as the engine commits it, without the stage that measures:
/// what a server leaves that is stopped right after the commit.
struct Unmeasured(&'static str);

impl glossdb_engine::Write for Unmeasured {
    type Output = Option<i64>;
    type Error = glossdb_engine::EngineError;

    fn run(
        &mut self,
        session: &glossdb_engine::Session,
    ) -> Result<Option<glossdb_engine::Commit>, Self::Error> {
        session.run(self.0)?;
        Ok(Some(glossdb_engine::Commit {
            author: "agent:a1".into(),
            message: "r2".into(),
            results_of: None,
        }))
    }

    fn finish(self, _: &glossdb_engine::Session, snapshot: Option<i64>) -> Option<i64> {
        snapshot
    }
}

#[tokio::test]
async fn a_write_the_server_was_stopped_after_is_measured_when_the_lake_opens_again() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_
        .call(
            agent(),
            None,
            r#"CREATE SCHEMA s; CREATE SCHEMA s._checks; CREATE TABLE s.t AS SELECT 1 AS n;
               CREATE VIEW s._checks.c AS SELECT * FROM s.t WHERE n > 1;
               COMMENT ON VIEW s._checks.c IS '{"check": {"rule": "k1", "severity": "major"}, "reason": "w1"}';"#,
            Some("r1"),
        )
        .await
        .unwrap();
    lake_.close().await;
    drop(lake_);
    let engine = glossdb_engine::Engine::open(Config::directory(dir.path()).engine)
        .await
        .unwrap();
    let write = engine
        .write(Unmeasured("INSERT INTO s.t VALUES (2), (3)"))
        .await
        .unwrap()
        .unwrap();
    engine.close().await;
    drop(engine);

    let lake_ = open(dir.path()).await;
    let rows = read(
        &lake_,
        "SELECT value::BIGINT, snapshot_id FROM gloss.measurement \
         WHERE subject = 's.t' AND measure = 'row_count' ORDER BY snapshot_id DESC LIMIT 1",
    )
    .await;
    assert_eq!(
        rows[0],
        vec![Some("3".to_string()), Some(write.to_string())]
    );
    let check = read(
        &lake_,
        "SELECT broken_rows, snapshot_id FROM gloss.check_state WHERE check_view = 's._checks.c'",
    )
    .await;
    assert_eq!(
        check[0],
        vec![Some("2".to_string()), Some(write.to_string())]
    );
    // opened once more, nothing is due
    let snapshots = read(&lake_, "SELECT count(*) FROM lake.snapshots()").await;
    lake_.close().await;
    drop(lake_);
    let lake_ = open(dir.path()).await;
    assert_eq!(
        read(&lake_, "SELECT count(*) FROM lake.snapshots()").await,
        snapshots
    );
}

#[tokio::test]
async fn a_check_that_reads_the_catalog_runs_again_when_a_call_changes_the_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    let called = lake_
        .call(
            agent(),
            None,
            r#"CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE SCHEMA s._checks; CREATE TABLE s.t AS SELECT 1 AS a;
               CREATE VIEW s._checks.c AS SELECT 1 WHERE NOT EXISTS (SELECT 1 FROM duckdb_columns()
                 WHERE database_name = current_database() AND schema_name = 's'
                   AND table_name = 'u' AND column_name = 'b');
               COMMENT ON VIEW s._checks.c IS '{"check": {"rule": "k1", "severity": "major"}, "reason": "w1"}';"#,
            Some("r1"),
        )
        .await
        .unwrap();
    assert_eq!(ran(&called).len(), 1);
    // a write of rows changes no catalog entry
    let called = lake_
        .call(agent(), None, "INSERT INTO s.t VALUES (2)", Some("r2"))
        .await
        .unwrap();
    assert_eq!(ran(&called).len(), 0);
    let called = lake_
        .call(
            agent(),
            None,
            "CREATE TABLE s.u AS SELECT 1 AS b",
            Some("r3"),
        )
        .await
        .unwrap();
    assert_eq!(ran(&called).len(), 1);
    let state = read(
        &lake_,
        "SELECT broken_rows FROM gloss.check_state WHERE check_view = 's._checks.c'",
    )
    .await;
    assert_eq!(state, vec![text(&["0"])]);
}

#[tokio::test]
async fn a_new_lake_has_reads_on_its_own_records_and_they_follow_what_is_built_and_asked() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    let count = |view: &'static str| {
        let lake_ = &lake_;
        async move {
            read(lake_, &format!("SELECT count(*) FROM gloss.{view}")).await[0][0]
                .clone()
                .unwrap()
        }
    };
    // an output with two columns, one of which decides a check's rows
    lake_
        .call(
            agent(),
            None,
            r#"CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE SCHEMA s._checks; CREATE TABLE s.t AS SELECT 1 AS a, 2.0 AS n;
               INSERT INTO gloss.property (name, shape, description) VALUES ('p', '"DOUBLE"', 'd');
               COMMENT ON COLUMN s.t.n IS '{"p": 3, "reason": "w1"}';
               CREATE VIEW s._build.v AS SELECT a, n * gloss.fact('s.t.n', 'p')::DOUBLE AS m FROM s.t;
               COMMENT ON VIEW s._build.v IS '{"table": "s.o", "key": ["a"], "reason": "w2"}';
               CREATE VIEW s._checks.c AS SELECT * FROM s.o WHERE m < 0;
               COMMENT ON VIEW s._checks.c IS '{"check": {"rule": "k1", "severity": "major"}, "reason": "w3"}';"#,
            Some("r1"),
        )
        .await
        .unwrap();
    assert_eq!(
        read(&lake_, "SELECT table_name FROM gloss.output").await,
        vec![text(&["s.o"])]
    );
    assert_eq!(
        read(&lake_, "SELECT column_name FROM gloss.column_without_check").await,
        vec![text(&["a"])]
    );
    // the fact the agent stated is an assumption: it flows into one
    // column of the output, one check reads that column, and no question
    // is about it
    let assumed = "SELECT subject, key, output_columns, checks, asked FROM gloss.assumption";
    assert_eq!(
        read(&lake_, assumed).await,
        vec![text(&["s.t.n", "p", "1", "1", "false"])]
    );
    // the count of such a read is a measure, and a call that moves it
    // names it
    let covered = lake_
        .call(
            agent(),
            None,
            r#"CREATE VIEW s._checks.d AS SELECT * FROM s.o WHERE a IS NULL;
               COMMENT ON VIEW s._checks.d IS '{"check": {"rule": "k2", "severity": "major"}, "reason": "w4"}';"#,
            Some("r2"),
        )
        .await
        .unwrap();
    assert_eq!(count("column_without_check").await, "0");
    // the lake's own reads are read, not measured
    assert!(
        covered
            .moved
            .iter()
            .all(|m| !m.subject.starts_with("gloss."))
    );
    // a question about the column is about the fact, and waits for a person
    lake_
        .call(
            agent(),
            None,
            "INSERT INTO gloss.question (subjects, question, evidence) \
             VALUES (['s.t.n'], 'q1', 'e1')",
            Some("r3"),
        )
        .await
        .unwrap();
    // by now a second check reads the output's columns
    assert_eq!(
        read(&lake_, assumed).await,
        vec![text(&["s.t.n", "p", "1", "2", "true"])]
    );
    assert_eq!(count("question_open").await, "1");
    let id = read(&lake_, "SELECT id FROM gloss.question").await[0][0]
        .clone()
        .unwrap();
    lake_
        .call(
            person(),
            None,
            &format!("INSERT INTO gloss.decision (question_id, answer) VALUES ('{id}', 'x')"),
            Some("r4"),
        )
        .await
        .unwrap();
    assert_eq!(count("question_open").await, "0");
    // the reads are the server's, as all of its schema is
    let dropped = lake_
        .call(person(), None, "DROP VIEW gloss.load_not_read", Some("r5"))
        .await
        .unwrap_err();
    assert_eq!(dropped.code(), Some("kept_table"));
}

#[tokio::test]
async fn the_first_call_of_a_lake_may_take_a_part_of_todays_date() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_
        .call(
            agent(),
            None,
            "CREATE SCHEMA s; CREATE VIEW s.v AS SELECT year(current_date) AS y",
            Some("r1"),
        )
        .await
        .unwrap();
    assert_eq!(
        read(&lake_, "SELECT y > 2000 FROM s.v").await[0],
        text(&["true"])
    );
}

#[tokio::test]
async fn a_comment_names_one_decision_per_property_where_its_facts_rest_on_different_ones() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_
        .call(
            agent(),
            None,
            &format!(
                r#"{SETUP} {DECLARE_P}
                   INSERT INTO gloss.property (name, shape, description) VALUES ('q', '"VARCHAR"', 'd');
                   COMMENT ON COLUMN s.t.n IS '{{"p": {{"x": 1}}, "q": "u", "reason": "w1"}}';
                   INSERT INTO gloss.question (subjects, question) VALUES (['s.t.n'], 'q1');"#
            ),
            Some("r1"),
        )
        .await
        .unwrap();
    lake_
        .call(
            person(),
            None,
            "INSERT INTO gloss.decision (question_id, answer) SELECT id, 'yes' FROM gloss.question",
            Some("r2"),
        )
        .await
        .unwrap();
    let decision = read(&lake_, "SELECT id FROM gloss.decision").await[0][0]
        .clone()
        .unwrap();
    // the decision settles `p` and says nothing of `q`
    let applied = lake_
        .call(
            agent(),
            None,
            &format!(
                r#"COMMENT ON COLUMN s.t.n IS
                   '{{"p": {{"x": 1}}, "q": "u", "reason": "w2", "decision": {{"p": "{decision}"}}}}'"#
            ),
            Some("r3"),
        )
        .await
        .unwrap();
    assert_eq!(applied.stated, 1);
    let rests = read(
        &lake_,
        "SELECT key, decision_id IS NOT NULL FROM gloss.statement WHERE subject = 's.t.n' \
         QUALIFY row_number() OVER (PARTITION BY key ORDER BY stated_at DESC) = 1 ORDER BY key",
    )
    .await;
    assert_eq!(rests, vec![text(&["p", "true"]), text(&["q", "false"])]);
    // `q` is still the agent's to change, `p` is the person's
    let own = r#"COMMENT ON COLUMN s.t.n IS '{"p": {"x": 1}, "q": "v", "reason": "w3", "decision": {"p": "ID"}}'"#
        .replace("ID", &decision);
    lake_.call(agent(), None, &own, Some("r4")).await.unwrap();
    let persons = r#"COMMENT ON COLUMN s.t.n IS '{"p": {"x": 2}, "q": "v", "reason": "w4"}'"#;
    let refused = lake_
        .call(agent(), None, persons, Some("r5"))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Some("stated_by_a_person"));
}

/// The check `view` among those a call ran, with the rows it found.
fn found(called: &Called, view: &str) -> Option<u64> {
    called
        .checks
        .iter()
        .find(|c| c.view == view)
        .and_then(|c| c.broken_rows)
}

/// A person decides the question with this text; the decision's id.
async fn decided(lake_: &Lake, question: &str) -> String {
    lake_
        .call(
            person(),
            None,
            &format!(
                "INSERT INTO gloss.decision (question_id, answer) \
                 SELECT id, 'yes' FROM gloss.question WHERE question = '{question}'"
            ),
            Some("r"),
        )
        .await
        .unwrap();
    read(
        lake_,
        &format!(
            "SELECT d.id FROM gloss.decision d JOIN gloss.question q ON q.id = d.question_id \
             WHERE q.question = '{question}'"
        ),
    )
    .await[0][0]
        .clone()
        .unwrap()
}

#[tokio::test]
async fn a_contract_is_a_schema_with_declared_tables_agreed_by_a_person_and_then_built() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    // the engine takes no comment on a schema: the refusal names the row
    let refused = lake_
        .call(
            agent(),
            None,
            "CREATE SCHEMA c; COMMENT ON SCHEMA c IS '{}'",
            Some("r0"),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Some("schema_comment"));

    let on_schema = |more: &str| {
        format!(
            r#"INSERT INTO gloss.schema_comment (schema_name, comment) VALUES ('c',
               '{{"purpose": "p1", "usage": "u1", "limitations": "l1", "owner": "o1",
                 "sla": {{"frequency": "f1", "latency": "l1"}}, "instructions": "i1",
                 "constraints": ["k1"], "reason": "w1"{more}}}');"#
        )
    };
    let on_table = |more: &str| {
        format!(
            r#"COMMENT ON TABLE c.t IS '{{"grain": "g1", "key": ["a"], "reason": "w1"{more}}}';
               COMMENT ON COLUMN c.t.a IS '{{"description": "d1", "required": true, "reason": "w1"{more}}}';
               COMMENT ON COLUMN c.t.n IS '{{"description": "d2", "unit": "x", "reason": "w1"{more}}}';"#
        )
    };
    // the agent proposes: nothing is agreed, and nothing is built
    let proposed = lake_
        .call(
            agent(),
            None,
            &format!(
                "CREATE SCHEMA c; CREATE SCHEMA c._build; CREATE TABLE c.t (a INTEGER, n DOUBLE); {} {} \
                 INSERT INTO gloss.question (subjects, question) VALUES (['c'], 'q1');",
                on_schema(""),
                on_table("")
            ),
            Some("r1"),
        )
        .await
        .unwrap();
    assert_eq!(found(&proposed, "gloss._checks.item_open"), Some(13));
    assert_eq!(found(&proposed, "gloss._checks.table_not_built"), Some(1));
    let decision = decided(&lake_, "q1").await;
    let rests = format!(r#", "decision": "{decision}""#);
    let agreed = lake_
        .call(
            agent(),
            None,
            &format!("{} {}", on_schema(&rests), on_table(&rests)),
            Some("r3"),
        )
        .await
        .unwrap();
    // a decision agrees the terms of the subjects its question names
    assert_eq!(found(&agreed, "gloss._checks.item_open"), Some(6));
    lake_
        .call(
            agent(),
            None,
            // a question that puts a table before the person covers its columns
            "INSERT INTO gloss.question (subjects, question, proposal) \
             VALUES (['c.t'], 'q2', 'c.t')",
            Some("r3"),
        )
        .await
        .unwrap();
    let second = decided(&lake_, "q2").await;
    let agreed = lake_
        .call(
            agent(),
            None,
            &on_table(&format!(r#", "decision": "{second}""#)),
            Some("r3"),
        )
        .await
        .unwrap();
    assert_eq!(found(&agreed, "gloss._checks.item_open"), Some(0));

    // a kept view fills the declared table, and the terms stay on it
    let built = lake_
        .call(
            agent(),
            None,
            r#"CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE SCHEMA s._checks; CREATE TABLE s.raw AS SELECT 1 AS a, 2.0::DOUBLE AS n;
               CREATE VIEW c._build.v AS SELECT a, n FROM s.raw;
               COMMENT ON VIEW c._build.v IS '{"table": "c.t", "key": ["a"], "reason": "w2"}';"#,
            Some("r4"),
        )
        .await
        .unwrap();
    assert_eq!(built.brought.len(), 1);
    assert!(!built.brought[0].created);
    assert_eq!(built.brought[0].inserted, 1);
    assert_eq!(found(&built, "gloss._checks.table_not_built"), Some(0));
    assert_eq!(
        read(&lake_, "SELECT count(*) FROM gloss.term WHERE agreed").await[0],
        text(&["13"])
    );
    assert_eq!(
        read(&lake_, "SELECT table_name, contract FROM gloss.output").await,
        vec![text(&["c.t", "c"])]
    );

    // the contract reads as one document
    let document = read(
        &lake_,
        "SELECT document->>'status', document->'schema'->0->>'physicalName', \
                json_array_length(document->'schema'->0->'properties'), \
                document->'schema'->0->'properties'->0->>'primaryKey' \
         FROM gloss.odcs WHERE contract = 'c'",
    )
    .await;
    assert_eq!(document, vec![text(&["active", "c.t", "2", "true"])]);

    // what a person agreed is not an agent's to change
    let term = lake_
        .call(
            agent(),
            None,
            &on_schema("").replace("p1", "p2"),
            Some("r5"),
        )
        .await
        .unwrap_err();
    assert_eq!(term.code(), Some("stated_by_a_person"));

    // nor is an agreed column an agent's to drop through its view
    let dropped = lake_
        .call(
            agent(),
            None,
            "CREATE OR REPLACE VIEW c._build.v AS SELECT a FROM s.raw",
            Some("r5"),
        )
        .await
        .unwrap_err();
    assert_eq!(dropped.code(), Some("agreed_column"));

    // a kept table outside a contract is an output nobody agreed
    let outside = lake_
        .call(
            agent(),
            None,
            r#"CREATE VIEW s._build.v AS SELECT a FROM s.raw;
               COMMENT ON VIEW s._build.v IS '{"table": "s.o", "reason": "w3"}';"#,
            Some("r6"),
        )
        .await
        .unwrap();
    assert_eq!(
        found(&outside, "gloss._checks.output_without_contract"),
        Some(1)
    );
}

/// A tree of the lake: its tables in a top-level schema, its steps in
/// `_build` and its checks in `_checks`. A view of `_build` fills a
/// table of the tree, a view of `_checks` is run as a check, and every
/// name in the ledger is the whole path.
#[tokio::test]
async fn a_tree_keeps_its_steps_and_checks_in_its_parts_and_every_name_is_the_whole_path() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    let built = lake_
        .call(
            agent(),
            None,
            r#"CREATE SCHEMA s; CREATE TABLE s.t AS SELECT 1 AS a, 2.0::DOUBLE AS n;
               CREATE SCHEMA c; CREATE SCHEMA c._build; CREATE SCHEMA c._checks;
               CREATE VIEW c._build.v AS SELECT a, n FROM s.t;
               COMMENT ON VIEW c._build.v IS '{"table": "c.o", "key": ["a"], "reason": "r1"}';
               CREATE VIEW c._checks.k AS SELECT a FROM c.o WHERE n < 0;
               COMMENT ON VIEW c._checks.k IS '{"check": {"rule": "r", "severity": "major"}, "reason": "r1"}';"#,
            Some("r1"),
        )
        .await
        .unwrap();
    assert_eq!(built.brought.len(), 1);
    assert_eq!(built.brought[0].inserted, 1);
    assert_eq!(found(&built, "c._checks.k"), Some(0));
    assert_eq!(
        read(
            &lake_,
            "SELECT DISTINCT subject, source FROM gloss.lineage \
             WHERE source_kind IN ('query', 'column') AND subject NOT LIKE 'gloss%' ORDER BY ALL",
        )
        .await,
        vec![
            text(&["c._checks.k", "c.o.n"]),
            text(&["c._checks.k.a", "c.o.a"]),
            text(&["c.o", "c._build.v"]),
            text(&["c.o.a", "s.t.a"]),
            text(&["c.o.n", "s.t.n"]),
        ]
    );
    assert_eq!(
        read(
            &lake_,
            "SELECT schema_name, object_name FROM gloss.statement WHERE key = 'check' AND schema_name LIKE 'c.%'",
        )
        .await,
        vec![text(&["c._checks", "k"])]
    );
    // the lake's schemas are its trees; the server's own is one schema
    assert_eq!(lake_.schemas().await.unwrap(), vec!["c", "s"]);
    assert_eq!(
        read(
            &lake_,
            "SELECT schema_name FROM gloss.catalog_schemas WHERE tree NOT IN ('c', 's', 'main') ORDER BY 1",
        )
        .await,
        vec![text(&["gloss"]), text(&["gloss._checks"])]
    );
    // a check lives in `_checks`, a step in `_build`, the table it fills
    // in its own schema, and a load in the schema of its source
    for (statements, code) in [
        (
            r#"CREATE VIEW c.k2 AS SELECT a FROM c.o; COMMENT ON VIEW c.k2 IS '{"check": {"rule": "r", "severity": "major"}, "reason": "r"}'"#,
            "check_outside_checks",
        ),
        (
            r#"CREATE VIEW c.v2 AS SELECT a FROM s.t; COMMENT ON VIEW c.v2 IS '{"table": "c.o2", "reason": "r"}'"#,
            "step_outside_build",
        ),
        (
            r#"CREATE VIEW c._build.v2 AS SELECT a FROM s.t; COMMENT ON VIEW c._build.v2 IS '{"table": "s.o2", "reason": "r"}'"#,
            "table_outside_schema",
        ),
        (
            r#"CREATE VIEW c._build.v2 AS SELECT a FROM s.t; COMMENT ON VIEW c._build.v2 IS '{"load": "s", "table": "c.o2", "reason": "r"}'"#,
            "load_outside_source",
        ),
    ] {
        let refused = lake_
            .call(agent(), None, statements, Some("r2"))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), Some(code), "{statements}: {refused}");
    }
    // what would make a name unreadable is refused
    for (statement, code) in [
        ("CREATE TABLE c._build (a INTEGER)", "reserved_name"),
        (
            "CREATE VIEW c._build._checks AS SELECT 1 AS a",
            "reserved_name",
        ),
        ("CREATE SCHEMA c.x", "schema_layout"),
        ("CREATE SCHEMA c._build.x", "schema_layout"),
        ("CREATE SCHEMA _build", "schema_layout"),
        ("CREATE SCHEMA \"x.y\"", "schema_layout"),
    ] {
        let refused = lake_
            .call(agent(), None, statement, Some("r2"))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), Some(code), "{statement}: {refused}");
    }
    // a call opened on a part finds its own
    let inside = lake_
        .call(agent(), Some("c._build"), "SELECT count(*) FROM v", None)
        .await
        .unwrap();
    assert_eq!(cells(&inside), vec![text(&["1"])]);
}

/// The rows of one of the lake's own checks, as it stands.
#[tokio::test]
async fn a_contract_shows_its_facts_side_by_side() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    // a person states the purpose; an agent states two terms, builds the
    // table, writes a check and asks a question
    lake_
        .call(
            person(),
            None,
            r#"CREATE SCHEMA c; CREATE SCHEMA c._build; CREATE SCHEMA c._checks;
               CREATE TABLE c.t (a INTEGER, n DOUBLE);
               INSERT INTO gloss.schema_comment (schema_name, comment)
               VALUES ('c', '{"purpose": "p1", "reason": "w1"}')"#,
            Some("r1"),
        )
        .await
        .unwrap();
    lake_
        .call(
            agent(),
            None,
            r#"CREATE SCHEMA s;
               CREATE SCHEMA s._checks;
               CREATE TABLE s.raw AS SELECT * FROM (VALUES (1, 2.0::DOUBLE), (NULL, 3.0)) v(a, n);
               CREATE TABLE s.other AS SELECT 1 AS a;
               COMMENT ON COLUMN s.raw.a IS '{"required": true, "reason": "w2"}';
               COMMENT ON COLUMN s.raw.n IS '{"unit": "x", "reason": "w2"}';
               COMMENT ON COLUMN s.other.a IS '{"allowed_values": ["2"], "reason": "w2"}';
               CREATE VIEW s._checks.k AS SELECT * FROM s.raw WHERE n > 2;
               COMMENT ON VIEW s._checks.k IS '{"check": {"rule": "k0", "severity": "critical"}, "reason": "w2"}';
               CREATE VIEW s._checks.o AS SELECT * FROM s.other;
               COMMENT ON VIEW s._checks.o IS '{"check": {"rule": "k9", "severity": "critical"}, "reason": "w2"}';
               COMMENT ON COLUMN c.t.a IS '{"required": true, "reason": "w2"}';
               COMMENT ON COLUMN c.t.n IS '{"unit": "x", "reason": "w2"}';
               CREATE VIEW c._build.v AS SELECT a, n FROM s.raw;
               COMMENT ON VIEW c._build.v IS '{"table": "c.t", "reason": "w2"}';
               CREATE VIEW c._checks.k AS SELECT * FROM c.t WHERE n > 2;
               COMMENT ON VIEW c._checks.k IS '{"check": {"rule": "k1", "severity": "critical"}, "reason": "w2"}';
               INSERT INTO gloss.question (subjects, question)
               VALUES (['c.t.n'], 'q1'), (['c._checks.k'], 'q2'), (['s.raw'], 'q3')"#,
            Some("r2"),
        )
        .await
        .unwrap();
    assert_eq!(
        read(
            &lake_,
            "SELECT contract, terms_decided, terms_measured, terms_assumed, \
                    terms_missing = (SELECT count(*) FROM gloss._checks.item_open) - 2, terms_not_holding, \
                    checks, checks_untested, checks_red_critical, checks_red_major, \
                    checks_red_minor, checks_failed, questions_open, oldest_question_at IS NOT NULL \
             FROM gloss.contract_state"
        )
        .await,
        vec![text(&[
            "c", "1", "1", "1", "true", "1", "1", "1", "1", "0", "0", "0", "2", "true"
        ])]
    );
    // what is not green on the table its own is built from is named
    // beside it: a check there and a required column with an empty
    // value. A table it does not read, with a red check and a broken
    // fact of its own, is not counted
    assert_eq!(
        read(
            &lake_,
            "SELECT upstream_checks_red, upstream_checks_red_critical, upstream_facts_not_holding \
             FROM gloss.contract_state"
        )
        .await,
        vec![text(&["1", "1", "1"])]
    );
    // a question that names a column is about the facts on it; one
    // that names a table alone says nothing about its columns
    assert_eq!(
        read(
            &lake_,
            "SELECT subject, asked FROM gloss.assumption WHERE key = 'unit' ORDER BY 1"
        )
        .await,
        vec![text(&["c.t.n", "true"]), text(&["s.raw.n", "false"])]
    );
    // a question about one of its checks is about the contract, one
    // about a source is not; a person answers both: nothing waits
    decided(&lake_, "q1").await;
    decided(&lake_, "q2").await;
    assert_eq!(
        read(
            &lake_,
            "SELECT questions_open, oldest_question_at IS NULL FROM gloss.contract_state"
        )
        .await,
        vec![text(&["0", "true"])]
    );
}

async fn broken(lake_: &Lake, check: &str) -> Option<String> {
    read(
        lake_,
        &format!(
            "SELECT broken_rows FROM gloss.check_state WHERE check_view = 'gloss._checks.{check}'"
        ),
    )
    .await
    .first()
    .and_then(|row| row[0].clone())
}

#[tokio::test]
async fn a_stated_relationship_a_required_column_and_allowed_values_are_checked_without_a_view_of_ones_own()
 {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_
        .call(
            agent(),
            None,
            "CREATE SCHEMA s; \
             CREATE TABLE s.p AS SELECT * FROM (VALUES (1), (2)) v(k); \
             CREATE TABLE s.c AS SELECT * FROM (VALUES (1, 'x'), (3, 'y'), (3, NULL), (NULL, 'x')) v(k, t);",
            Some("r1"),
        )
        .await
        .unwrap();
    // nothing is stated yet: nothing is red
    for check in [
        "relationship_orphans",
        "required_empty",
        "value_not_allowed",
    ] {
        assert_eq!(broken(&lake_, check).await.as_deref(), Some("0"), "{check}");
    }
    // the unique, filled column is a candidate for a key; the others are not
    assert_eq!(
        read(
            &lake_,
            "SELECT table_name, column_name FROM gloss.key_candidate ORDER BY ALL"
        )
        .await,
        vec![text(&["s.p", "k"])]
    );

    let stated = lake_
        .call(
            agent(),
            None,
            r#"INSERT INTO gloss.relationship (from_table, from_columns, to_table, to_columns, note)
               VALUES ('s.c', ['k'], 's.p', ['k'], 'n');
               COMMENT ON COLUMN s.c.t IS '{"required": true, "allowed_values": ["x"], "reason": "w"}'"#,
            Some("r2"),
        )
        .await
        .unwrap();
    // two rows point to a key that is not there; the row without a key is no orphan
    assert_eq!(
        read(
            &lake_,
            "SELECT orphan_rows FROM gloss._checks.relationship_orphans"
        )
        .await,
        vec![text(&["2"])]
    );
    assert_eq!(
        read(
            &lake_,
            "SELECT subject, empty_rows FROM gloss._checks.required_empty"
        )
        .await,
        vec![text(&["s.c.t", "1"])]
    );
    assert_eq!(
        read(
            &lake_,
            "SELECT subject, rows_outside, values_outside[1].value, values_outside[1].rows \
             FROM gloss._checks.value_not_allowed"
        )
        .await,
        vec![text(&["s.c.t", "1", "y", "1"])]
    );
    // the call that stated them names the three as not green
    for check in [
        "relationship_orphans",
        "required_empty",
        "value_not_allowed",
    ] {
        assert_eq!(
            found(&stated, &format!("gloss._checks.{check}")),
            Some(1),
            "{check}"
        );
    }

    // the data is put right: each check follows without being asked
    lake_
        .call(
            agent(),
            None,
            "INSERT INTO s.p VALUES (3); UPDATE s.c SET t = 'x' WHERE t IS DISTINCT FROM 'x'",
            Some("r3"),
        )
        .await
        .unwrap();
    for check in [
        "relationship_orphans",
        "required_empty",
        "value_not_allowed",
    ] {
        assert_eq!(broken(&lake_, check).await.as_deref(), Some("0"), "{check}");
    }

    // a relationship to a column that is not there is a finding, not a failed call
    lake_
        .call(
            agent(),
            None,
            "INSERT INTO gloss.relationship (from_table, from_columns, to_table, to_columns, note) \
             VALUES ('s.c', ['t'], 's.p', ['nowhere'], 'n')",
            Some("r4"),
        )
        .await
        .unwrap();
    assert_eq!(
        read(&lake_, "SELECT from_columns::VARCHAR, error IS NOT NULL FROM gloss._checks.relationship_orphans").await,
        vec![text(&["[t]", "true"])]
    );
    // a newer row for the same columns that names no table withdraws it
    lake_
        .call(
            agent(),
            None,
            "INSERT INTO gloss.relationship (from_table, from_columns, note) VALUES ('s.c', ['t'], 'not one')",
            Some("r5"),
        )
        .await
        .unwrap();
    assert_eq!(
        broken(&lake_, "relationship_orphans").await.as_deref(),
        Some("0")
    );
}

#[tokio::test]
async fn a_check_states_its_severity_and_one_written_in_the_lake_is_marked_as_untested() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    let check = |stated: &str| {
        format!(
            r#"CREATE OR REPLACE VIEW s._checks.c AS SELECT * FROM s.t WHERE n > 50;
               COMMENT ON VIEW s._checks.c IS '{{"check": {stated}, "reason": "w1"}}'"#
        )
    };
    lake_.call(agent(), None, SETUP, Some("r1")).await.unwrap();
    // a check without a severity, or with a word that is none, is refused
    for stated in [r#"{"rule": "k1"}"#, r#"{"rule": "k1", "severity": "x"}"#] {
        let refused = lake_
            .call(agent(), None, &check(stated), Some("r2"))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), Some("wrong_shape"), "{stated}");
    }
    let called = lake_
        .call(
            agent(),
            None,
            &format!(
                "{}; INSERT INTO gloss.relationship (from_table, from_columns, to_table, to_columns) \
                 VALUES ('s.t', ['n'], 's.t', ['a'])",
                check(r#"{"rule": "k1", "severity": "critical"}"#)
            ),
            Some("r2"),
        )
        .await
        .unwrap();
    // the call names the severity of each check, and marks the one
    // written here: the lake's own is tested with the server
    let named = |view: &str| {
        called
            .checks
            .iter()
            .find(|c| c.view == view)
            .map(|c| (c.broken_rows, c.severity.as_deref(), c.untested))
    };
    assert_eq!(
        named("s._checks.c"),
        Some((Some(1), Some("critical"), true))
    );
    assert_eq!(
        named("gloss._checks.relationship_orphans"),
        Some((Some(1), Some("major"), false))
    );
    assert_eq!(
        read(
            &lake_,
            "SELECT check_view, severity, tested FROM gloss.check_state \
             WHERE broken_rows > 0 ORDER BY 1"
        )
        .await,
        vec![
            text(&["gloss._checks.relationship_orphans", "major", "built-in"]),
            text(&["s._checks.c", "critical", "untested"]),
        ]
    );

    // a rule of a contract carries its severity into the contract's document
    lake_
        .call(
            person(),
            None,
            r#"CREATE SCHEMA c; CREATE TABLE c.t (a INTEGER);
               INSERT INTO gloss.schema_comment (schema_name, comment)
               VALUES ('c', '{"purpose": "p1", "reason": "w1"}');
               COMMENT ON TABLE c.t IS '{"quality": [{"rule": "k2", "dimension": "accuracy", "severity": "minor"}], "reason": "w1"}'"#,
            Some("r3"),
        )
        .await
        .unwrap();
    assert_eq!(
        read(
            &lake_,
            "SELECT document->'schema'->0->'quality'->0->>'severity' FROM gloss.odcs"
        )
        .await,
        vec![text(&["minor"])]
    );
}

/// Every fact as it stands: its subject, its key, what it rests on and
/// whether it holds.
async fn facts_now(lake_: &Lake) -> Vec<Vec<Option<String>>> {
    read(
        lake_,
        "SELECT subject, key, basis, holds FROM gloss.fact_now ORDER BY subject, key",
    )
    .await
}

#[tokio::test]
async fn every_stated_fact_says_what_it_rests_on_and_a_watched_one_whether_it_holds() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_
        .call(
            agent(),
            None,
            r#"CREATE SCHEMA s; CREATE SCHEMA s._build;
               CREATE TABLE s.p AS SELECT * FROM (VALUES (1), (2)) v(k);
               CREATE TABLE s.c AS SELECT * FROM (VALUES (1, 'x'), (3, 'y'), (3, NULL)) v(k, t);
               CREATE VIEW s._build.o AS SELECT k FROM s.p;
               COMMENT ON VIEW s._build.o IS '{"table": "s.o", "key": ["k"], "reason": "w"}';
               INSERT INTO gloss.relationship (from_table, from_columns, to_table, to_columns, note)
               VALUES ('s.c', ['k'], 's.p', ['k'], 'n');
               COMMENT ON COLUMN s.c.t IS '{"required": true, "allowed_values": ["x"], "reason": "w"}';
               COMMENT ON COLUMN s.c.k IS '{"unit": "u", "reason": "w"}'"#,
            Some("r1"),
        )
        .await
        .unwrap();
    let row = |subject: &str, key: &str, basis: &str, holds: Option<&str>| {
        vec![
            Some(subject.to_string()),
            Some(key.to_string()),
            Some(basis.to_string()),
            holds.map(str::to_string),
        ]
    };
    // a key the server holds and the three the lake checks are measured,
    // and say that the data breaks them; a unit nothing watches is
    // assumed; what tells the server to keep a table is no fact about data
    assert_eq!(
        facts_now(&lake_).await,
        vec![
            row("s._build.o", "key", "measured", Some("true")),
            row("s.c", "relationship", "measured", Some("false")),
            row("s.c.k", "unit", "assumed", None),
            row("s.c.t", "allowed_values", "measured", Some("false")),
            row("s.c.t", "required", "measured", Some("false")),
        ]
    );

    // with the measures in, one fact is left assumed
    assert_eq!(
        read(&lake_, "SELECT count(*) FROM gloss.assumption").await,
        vec![text(&["1"])]
    );

    // the data is put right: the facts hold, and rest on what they did
    lake_
        .call(
            agent(),
            None,
            "INSERT INTO s.p VALUES (3); UPDATE s.c SET t = 'x' WHERE t IS DISTINCT FROM 'x'",
            Some("r2"),
        )
        .await
        .unwrap();
    assert_eq!(
        read(
            &lake_,
            "SELECT count(*) FROM gloss.fact_now WHERE basis = 'measured' AND holds"
        )
        .await,
        vec![text(&["4"])]
    );

    // a decision on another subject decides nothing about this one
    lake_
        .call(
            agent(),
            None,
            "INSERT INTO gloss.question (subjects, question) \
             VALUES (['s.p'], 'q0'), (['s.c', 's.c.k'], 'q1')",
            Some("r3"),
        )
        .await
        .unwrap();
    let other = decided(&lake_, "q0").await;
    let unit = |decision: &str| {
        format!(
            r#"COMMENT ON COLUMN s.c.k IS '{{"unit": "u", "reason": "w", "decision": "{decision}"}}'"#
        )
    };
    lake_
        .call(agent(), None, &unit(&other), Some("r4"))
        .await
        .unwrap();
    assert_eq!(
        facts_now(&lake_).await[2],
        row("s.c.k", "unit", "assumed", None)
    );

    // the decision on a question that names the subject decides it, a
    // relationship of the table too; a decided fact still says if it holds
    let named = decided(&lake_, "q1").await;
    let relationship = |decision: &str| {
        format!(
            "INSERT INTO gloss.relationship \
             (from_table, from_columns, to_table, to_columns, note, decision_id) \
             VALUES ('s.c', ['k'], 's.p', ['k'], 'n', {decision})"
        )
    };
    lake_
        .call(
            agent(),
            None,
            &format!("{}; {}", unit(&named), relationship(&format!("'{named}'"))),
            Some("r5"),
        )
        .await
        .unwrap();
    let now = facts_now(&lake_).await;
    assert_eq!(now[1], row("s.c", "relationship", "decided", Some("true")));
    assert_eq!(now[2], row("s.c.k", "unit", "decided", None));

    // a relationship names a decision that is there, and an agent does
    // not replace one that rests on a person's
    let unknown = lake_
        .call(agent(), None, &relationship("'none'"), Some("r6"))
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), Some("unknown_decision"));
    let replaced = lake_
        .call(agent(), None, &relationship("NULL"), Some("r6"))
        .await
        .unwrap_err();
    assert_eq!(replaced.code(), Some("stated_by_a_person"));
    lake_
        .call(person(), None, &relationship("NULL"), Some("r6"))
        .await
        .unwrap();
}

#[tokio::test]
async fn the_lakes_functions_read_a_table_by_its_name_and_a_check_built_on_one_knows_its_columns() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_
        .call(
            agent(),
            None,
            "CREATE SCHEMA s; CREATE SCHEMA s._checks; \
             CREATE TABLE s.p AS SELECT * FROM (VALUES (1, 1), (1, 2), (1, 2)) v(a, b); \
             CREATE TABLE s.c AS SELECT * FROM (VALUES (1, 2), (1, 3)) v(a, b); \
             CREATE TABLE s.x AS SELECT * FROM (VALUES \
               ('1,5', '03/04/2025', 1), ('N/A', '13/04/2025', 2), ('2', '05-Mar-25', 3), ('0010', NULL, 4), ('N/A', 'soon', 5)) v(amount, day, n);",
            Some("r1"),
        )
        .await
        .unwrap();
    // a key of two columns that repeats; a pair the other table does not hold
    assert_eq!(
        read(&lake_, "SELECT rows FROM gloss.key_repeats('s.p', (a, b))").await,
        vec![text(&["2"])]
    );
    assert_eq!(
        read(
            &lake_,
            "SELECT key::VARCHAR, rows FROM gloss.orphans('s.c', (a, b), 's.p', (a, b))"
        )
        .await,
        vec![text(&["(1, 3)", "1"])]
    );
    // two of three values of one column are values of the other
    assert_eq!(
        read(
            &lake_,
            "SELECT a_values, b_values, shared_values, a_rows_outside, a_only::VARCHAR \
             FROM gloss.value_overlap('s.x', n, 's.c', b)"
        )
        .await,
        vec![text(&["5", "2", "2", "3", "[1, 4, 5]"])]
    );
    // the text columns only, each with what its values read as
    assert_eq!(
        read(
            &lake_,
            "SELECT column_name, filled, empty_texts, numbers + numbers_with_comma, dates_day_first, dates_month_first, \
                    dates_month_named, dates_two_readings, other, other_commonest[1].shape \
             FROM gloss.text_shape('s.x') ORDER BY 1"
        )
        .await,
        vec![
            text(&["amount", "5", "2", "2", "0", "0", "0", "0", "1", "9999"]),
            text(&["day", "4", "0", "0", "2", "1", "1", "1", "1", "A"]),
        ]
    );
    // free text has many shapes and lists none; the columns come in the table's order
    lake_
        .call(
            agent(),
            None,
            "CREATE TABLE s.w AS SELECT 'k' || i AS z_code, repeat('ab ', i % 7 + 1) || repeat('9', i % 9 + 1) AS a_note \
             FROM range(1, 61) r(i)",
            Some("r1b"),
        )
        .await
        .unwrap();
    assert_eq!(
        read(
            &lake_,
            "SELECT column_name, other, other_shapes, len(other_commonest) FROM gloss.text_shape('s.w')"
        )
        .await,
        vec![text(&["z_code", "60", "2", "2"]), text(&["a_note", "60", "60", "0"])]
    );
    // a check that calls a function of the lake has the columns it reads in its lineage
    lake_
        .call(
            agent(),
            None,
            r#"CREATE VIEW s._checks.pairs AS SELECT * FROM gloss.orphans('s.c', (a, b), 's.p', (a, b));
               COMMENT ON VIEW s._checks.pairs IS '{"check": {"rule": "x", "severity": "major"}, "reason": "w"}'"#,
            Some("r2"),
        )
        .await
        .unwrap();
    let reads = read(
        &lake_,
        "SELECT DISTINCT source FROM gloss.lineage \
         WHERE subject = 's._checks.pairs' AND source_kind = 'column' ORDER BY 1",
    )
    .await;
    assert_eq!(
        reads,
        vec![
            text(&["s.c.a"]),
            text(&["s.c.b"]),
            text(&["s.p.a"]),
            text(&["s.p.b"])
        ]
    );
    let fixed = lake_
        .call(agent(), None, "INSERT INTO s.p VALUES (1, 3)", Some("r3"))
        .await
        .unwrap();
    assert_eq!(found(&fixed, "s._checks.pairs"), Some(0));
}

#[tokio::test]
async fn a_load_types_its_columns_and_the_lines_it_cannot_type_are_counted_shown_and_checked() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    let data = dir.path().join("src");
    std::fs::create_dir_all(&data).unwrap();
    let file = data.join("f.csv");
    std::fs::write(
        &file,
        "a,n,d\n1,2.5,03/04/2025\n2,N/A,13/04/2025\n3,x,05-Mar-25\n",
    )
    .unwrap();
    let location = data.display();
    let load = |options: &str| {
        format!(
            r#"CREATE OR REPLACE VIEW src._build.f AS
                 SELECT a, n, src._build.read_day(d) AS d FROM read_csv('{location}/f.csv'{options});
               COMMENT ON VIEW src._build.f IS '{{"load": "src", "table": "src.f", "key": ["a"], "reason": "w"}}'"#
        )
    };
    lake_
        .call(
            agent(),
            None,
            &format!(
                "INSERT INTO gloss.source (name, location, description) VALUES ('src', '{location}', 'd'); \
                 CREATE SCHEMA src; CREATE SCHEMA src._build; \
                 CREATE MACRO src._build.read_day(x) AS \
                   coalesce(try_strptime(x, '%d/%m/%Y'), try_strptime(x, '%d-%b-%y'))::DATE; {}",
                load("")
            ),
            Some("r1"),
        )
        .await
        .unwrap();
    // as delivered, one text makes the column of numbers a column of text
    let kinds = "SELECT data_type FROM gloss.catalog_columns \
                 WHERE schema_name = 'src' AND table_name = 'f' ORDER BY column_name";
    assert_eq!(
        read(&lake_, kinds).await,
        vec![text(&["BIGINT"]), text(&["DATE"]), text(&["VARCHAR"])]
    );

    // typed in the load, with the texts that stand for no value: the line
    // that does not fit is left out, counted, shown and red
    let typed = lake_
        .call(
            agent(),
            None,
            &load(", nullstr = gloss.empty_texts(), types = {'n': 'DOUBLE'}, store_rejects = true"),
            Some("r2"),
        )
        .await
        .unwrap();
    let brought = &typed.brought[0];
    assert_eq!(brought.rejected, Some(1));
    assert!(
        brought
            .rejected_sample
            .as_deref()
            .is_some_and(|s| s.contains("\"line\":4"))
    );
    // of the two rows that stayed, one value differs once read as a number
    assert_eq!(
        brought.retyped,
        vec![(
            "n".to_string(),
            "VARCHAR".to_string(),
            "DOUBLE".to_string(),
            Some(1)
        )]
    );
    assert_eq!(
        read(&lake_, "SELECT a, n, d FROM src.f ORDER BY a").await,
        vec![
            text(&["1", "2.5", "2025-04-03"]),
            vec![Some("2".into()), None, Some("2025-04-13".into())]
        ]
    );
    assert_eq!(found(&typed, "gloss._checks.load_rejected_rows"), Some(1));
    let shown = typed
        .checks
        .iter()
        .find(|c| c.view == "gloss._checks.load_rejected_rows")
        .and_then(|c| c.sample.clone())
        .unwrap();
    assert!(shown.contains("src.f"));

    // the file put right and loaded again: nothing is rejected, the check is green
    std::fs::write(
        &file,
        "a,n,d\n1,2.5,03/04/2025\n2,N/A,13/04/2025\n3,7,05-Mar-25\n",
    )
    .unwrap();
    let again = lake_
        .call(
            agent(),
            None,
            "INSERT INTO gloss.load (query, note) VALUES ('src._build.f', 'n')",
            Some("r3"),
        )
        .await
        .unwrap();
    assert_eq!(again.brought[0].rejected, Some(0));
    assert_eq!(again.brought[0].inserted, 1);
    assert_eq!(found(&again, "gloss._checks.load_rejected_rows"), Some(0));
}

#[tokio::test]
async fn a_kept_table_whose_key_column_is_retyped_or_new_is_written_whole_and_the_call_holds() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_.call(agent(), None, SETUP, Some("r1")).await.unwrap();
    let keep = |select: &str, key: &str| {
        format!(
            r#"CREATE OR REPLACE VIEW s._build.v AS SELECT {select} FROM s.t;
               COMMENT ON VIEW s._build.v IS '{{"table": "s.k", "key": {key}, "reason": "w"}}'"#
        )
    };
    lake_
        .call(
            agent(),
            None,
            &keep("a::VARCHAR AS a, n::VARCHAR AS n", r#"["a"]"#),
            Some("r2"),
        )
        .await
        .unwrap();
    // the key column and a value column change their type in one call
    let retyped = lake_
        .call(agent(), None, &keep("a, n", r#"["a"]"#), Some("r3"))
        .await
        .unwrap();
    assert!(retyped.brought[0].whole);
    assert_eq!(retyped.brought[0].retyped.len(), 2);
    // a key that names a column the table did not have yet
    let wider = lake_
        .call(
            agent(),
            None,
            &keep("a, n, a + 1 AS b", r#"["a", "b"]"#),
            Some("r4"),
        )
        .await
        .unwrap();
    assert_eq!(wider.brought[0].inserted, 2);
    assert_eq!(rows_of(&lake_, "s.k").await.len(), 2);
}

fn s(v: &str) -> Option<String> {
    Some(v.to_string())
}

#[tokio::test]
async fn a_stated_range_a_pattern_and_a_row_count_are_checked_without_a_view_of_ones_own() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    let checks = [
        "value_out_of_range",
        "value_not_matching",
        "row_count_outside",
    ];
    lake_
        .call(
            agent(),
            None,
            "CREATE SCHEMA c; \
             CREATE TABLE c.t AS SELECT * FROM (VALUES \
               (1, DATE '2020-01-01', 'AB'), (5, DATE '2021-06-01', 'CD'), \
               (9, DATE '1700-01-01', 'x1'), (NULL, NULL, NULL)) v(n, d, code);",
            Some("r1"),
        )
        .await
        .unwrap();
    // nothing is stated yet: nothing is red
    for check in checks {
        assert_eq!(broken(&lake_, check).await.as_deref(), Some("0"), "{check}");
    }

    let stated = lake_
        .call(
            agent(),
            None,
            r#"INSERT INTO gloss.schema_comment (schema_name, comment)
               VALUES ('c', '{"purpose": "p", "reason": "w"}');
               COMMENT ON TABLE c.t IS '{"row_count": {"minimum": 5, "maximum": null}, "reason": "w"}';
               COMMENT ON COLUMN c.t.n IS '{"minimum": 2, "maximum": 9, "reason": "w"}';
               COMMENT ON COLUMN c.t.d IS '{"minimum": "1753-01-01", "reason": "w"}';
               COMMENT ON COLUMN c.t.code IS '{"pattern": "^[A-Z]{2}$", "reason": "w"}'"#,
            Some("r2"),
        )
        .await
        .unwrap();
    // one number lies below, none above; one date lies before; an empty
    // value breaks neither
    assert_eq!(
        read(
            &lake_,
            "SELECT subject, bound, rows_outside, values_outside[1].value \
             FROM gloss._checks.value_out_of_range ORDER BY 1"
        )
        .await,
        vec![
            text(&["c.t.d", "minimum", "1", "1700-01-01"]),
            text(&["c.t.n", "minimum", "1", "1"])
        ]
    );
    assert_eq!(
        read(
            &lake_,
            "SELECT subject, rows_outside, values_outside[1].value FROM gloss._checks.value_not_matching"
        )
        .await,
        vec![text(&["c.t.code", "1", "x1"])]
    );
    assert_eq!(
        read(
            &lake_,
            "SELECT subject, row_count, minimum FROM gloss._checks.row_count_outside"
        )
        .await,
        vec![text(&["c.t", "4", "5"])]
    );
    // the call that stated them names them as not green, by their rows
    assert_eq!(found(&stated, "gloss._checks.value_out_of_range"), Some(2));
    assert_eq!(found(&stated, "gloss._checks.value_not_matching"), Some(1));
    assert_eq!(found(&stated, "gloss._checks.row_count_outside"), Some(1));
    // each is a fact the lake watches, and says whether it holds
    assert_eq!(
        read(
            &lake_,
            "SELECT subject, key, basis, holds FROM gloss.fact_now \
             WHERE key IN ('minimum', 'maximum', 'pattern', 'row_count') ORDER BY 1, 2"
        )
        .await,
        vec![
            text(&["c.t", "row_count", "measured", "false"]),
            text(&["c.t.code", "pattern", "measured", "false"]),
            text(&["c.t.d", "minimum", "measured", "false"]),
            text(&["c.t.n", "maximum", "measured", "true"]),
            text(&["c.t.n", "minimum", "measured", "false"]),
        ]
    );
    // the contract's document carries them under the standard's names
    assert_eq!(
        read(
            &lake_,
            "WITH p AS (SELECT unnest(from_json(document->'schema'->0->'properties', '[\"JSON\"]')) AS p, \
                               document->'schema'->0->'quality'->0 AS q FROM gloss.odcs) \
             SELECT p->>'name', p->'logicalTypeOptions'->>'minimum', p->'logicalTypeOptions'->>'maximum', \
                    p->'logicalTypeOptions'->>'pattern', q->>'metric', q->>'mustBeGreaterOrEqualTo' \
             FROM p ORDER BY 1"
        )
        .await,
        vec![
            vec![s("code"), None, None, s("^[A-Z]{2}$"), s("rowCount"), s("5")],
            vec![s("d"), s("1753-01-01"), None, None, s("rowCount"), s("5")],
            vec![s("n"), s("2"), s("9"), None, s("rowCount"), s("5")],
        ]
    );

    // the data is put right: each check follows without being asked
    lake_
        .call(
            agent(),
            None,
            "UPDATE c.t SET n = 2, d = DATE '1800-01-01', code = 'XY' WHERE n = 1 OR n = 9; \
             INSERT INTO c.t VALUES (3, DATE '2000-01-01', 'ZZ')",
            Some("r3"),
        )
        .await
        .unwrap();
    for check in checks {
        assert_eq!(broken(&lake_, check).await.as_deref(), Some("0"), "{check}");
    }

    // a minimum that is no value of the column's type is a finding, not a failed call
    lake_
        .call(
            agent(),
            None,
            r#"COMMENT ON COLUMN c.t.d IS '{"minimum": "soon", "reason": "w"}'"#,
            Some("r4"),
        )
        .await
        .unwrap();
    assert_eq!(
        read(
            &lake_,
            "SELECT subject, error IS NOT NULL FROM gloss._checks.value_out_of_range"
        )
        .await,
        vec![text(&["c.t.d", "true"])]
    );
}

#[tokio::test]
async fn a_column_is_classed_by_the_engines_type_whatever_its_parameters() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_
        .call(
            agent(),
            None,
            r#"CREATE SCHEMA c;
               CREATE TABLE c.t (a BIGINT, tags INTEGER[], amount DECIMAL(12,2), span INTERVAL,
                                 st STRUCT(a INTEGER), m MAP(VARCHAR, BIGINT), ts TIMESTAMPTZ,
                                 tm TIME, d DATE, b BOOLEAN, f DOUBLE, name VARCHAR);
               INSERT INTO c.t (a, tags, amount) VALUES (1, [1, 2], 2.50), (2, [3], 4.00);
               INSERT INTO gloss.schema_comment (schema_name, comment)
               VALUES ('c', '{"purpose": "p1", "reason": "w1"}');"#,
            Some("r1"),
        )
        .await
        .unwrap();

    // a list of numbers is no number: the table is measured all the
    // same, and what adds up has its sum
    let measured = read(
        &lake_,
        "SELECT subject, measure, value::DOUBLE::VARCHAR FROM gloss.measurement \
         WHERE subject IN ('c.t', 'c.t.tags', 'c.t.amount') AND error IS NULL \
           AND measure IN ('row_count', 'sum') ORDER BY ALL",
    )
    .await;
    assert_eq!(
        measured,
        vec![
            text(&["c.t", "row_count", "2.0"]),
            text(&["c.t.amount", "sum", "6.5"]),
        ]
    );

    // the contract names each column's type by its class
    let types = read(
        &lake_,
        "SELECT string_agg((p.value->>'name') || '=' || (p.value->>'logicalType'), ' ' \
                           ORDER BY p.key::INT) \
         FROM gloss.odcs o, json_each(o.document->'schema'->0->'properties') p \
         WHERE o.contract = 'c'",
    )
    .await;
    assert_eq!(
        types,
        vec![text(&[
            "a=integer tags=array amount=number span=string st=object m=object \
             ts=timestamp tm=time d=date b=boolean f=number name=string"
        ])]
    );
}

#[tokio::test]
async fn a_name_with_a_dot_is_one_subject_in_every_read() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_
        .call(
            agent(),
            None,
            r#"CREATE SCHEMA c;
               CREATE TABLE c."t.1" ("a.b" BIGINT, n DOUBLE);
               INSERT INTO c."t.1" VALUES (1, 2.0), (2, 2.0);
               INSERT INTO gloss.schema_comment (schema_name, comment)
               VALUES ('c', '{"purpose": "p1", "reason": "w1"}');
               COMMENT ON COLUMN c."t.1"."a.b" IS '{"description": "d1", "reason": "w1"}';"#,
            Some("r1"),
        )
        .await
        .unwrap();
    // the contract covers the table and its columns, and the fact on
    // the column is a term of it
    assert_eq!(
        read(
            &lake_,
            "SELECT subject FROM gloss.contract_subject WHERE stated_on <> 'contract' ORDER BY position, subject"
        )
        .await,
        vec![
            text(&[r#"c."t.1""#]),
            text(&[r#"c."t.1"."a.b""#]),
            text(&[r#"c."t.1".n"#]),
        ]
    );
    assert_eq!(
        read(
            &lake_,
            "SELECT subject, table_name, column_name FROM gloss.term WHERE property = 'description'"
        )
        .await,
        vec![text(&[r#"c."t.1"."a.b""#, "t.1", "a.b"])]
    );
    // the reads that join the catalog to what was measured find it
    assert_eq!(
        read(
            &lake_,
            "SELECT table_name, column_name FROM gloss.key_candidate"
        )
        .await,
        vec![text(&[r#"c."t.1""#, "a.b"])]
    );
    assert_eq!(
        read(
            &lake_,
            "SELECT table_name, column_name FROM gloss.column_without_check ORDER BY ALL"
        )
        .await,
        vec![text(&[r#"c."t.1""#, "a.b"]), text(&[r#"c."t.1""#, "n"])]
    );
    assert_eq!(
        read(
            &lake_,
            "SELECT document->'schema'->0->>'physicalName', \
                    document->'schema'->0->'properties'->0->>'description' FROM gloss.odcs"
        )
        .await,
        vec![text(&[r#"c."t.1""#, "d1"])]
    );
}

#[tokio::test]
async fn a_name_written_in_another_case_is_the_name_the_catalog_holds() {
    let dir = tempfile::tempdir().unwrap();
    let lake_ = open(dir.path()).await;
    lake_
        .call(
            agent(),
            None,
            r#"CREATE SCHEMA s; CREATE SCHEMA s._build;
               CREATE TABLE s.raw AS SELECT 1 AS a, 2.0::DOUBLE AS n;
               CREATE VIEW s._build.v AS SELECT a, n FROM s.raw;
               COMMENT ON VIEW s._build.v IS '{"table": "s.k", "key": ["a"], "reason": "w1"}';"#,
            Some("r1"),
        )
        .await
        .unwrap();
    // the table the server keeps is not dropped under another spelling
    let dropped = lake_
        .call(agent(), None, "DROP TABLE S.K", Some("r2"))
        .await
        .unwrap_err();
    assert_eq!(dropped.code(), Some("result_table"));
    assert_eq!(
        read(&lake_, "SELECT count(*) FROM s.k").await,
        vec![text(&["1"])]
    );
    // a schema whose own name reads as the part of another is refused
    let odd = lake_
        .call(agent(), None, r#"CREATE SCHEMA "s._build""#, Some("r2"))
        .await
        .unwrap_err();
    assert_eq!(odd.code(), Some("not_read"));
    // a fact stated under another spelling is a fact on the column
    lake_
        .call(
            agent(),
            None,
            r#"COMMENT ON COLUMN S.RAW.A IS '{"description": "d1", "reason": "w2"}'"#,
            Some("r3"),
        )
        .await
        .unwrap();
    assert_eq!(
        read(
            &lake_,
            "SELECT subject, schema_name, object_name, column_name FROM gloss.statement \
             WHERE key = 'description'"
        )
        .await,
        vec![text(&["s.raw.a", "s", "raw", "a"])]
    );
    // a name inside a row a caller writes is kept as the catalog spells
    // it, so the relationship is measured and its orphans are found
    lake_
        .call(
            agent(),
            None,
            r#"CREATE TABLE s.p AS SELECT 2 AS k;
               INSERT INTO gloss.relationship (from_table, from_columns, to_table, to_columns)
               VALUES ('"S"."RAW"', ['A'], 'S.P', ['K']);
               INSERT INTO gloss.question (subjects, question, proposal)
               VALUES (['S.Raw.N', '"s".p', 'not.there'], 'q1', 'S.K')"#,
            Some("r4"),
        )
        .await
        .unwrap();
    assert_eq!(
        read(
            &lake_,
            "SELECT from_table, from_columns::VARCHAR, to_table, to_columns::VARCHAR, orphan_rows              FROM gloss._checks.relationship_orphans"
        )
        .await,
        vec![text(&["s.raw", "[a]", "s.p", "[k]", "1"])]
    );
    assert_eq!(
        read(
            &lake_,
            "SELECT subjects::VARCHAR, proposal FROM gloss.question"
        )
        .await,
        vec![text(&["[s.raw.n, s.p, not.there]", "s.k"])]
    );
    // a query that names a view of a part, in another case, reads that view
    lake_
        .call(
            agent(),
            None,
            "CREATE VIEW s._build.w AS SELECT a FROM S._BUILD.V",
            Some("r4"),
        )
        .await
        .unwrap();
    assert_eq!(
        edges(&lake_, "s._build.w").await,
        vec![edge("value", "view", "s._build.v", None)]
    );
    // what does not read as a name is refused
    let unread = lake_
        .call(
            agent(),
            None,
            "INSERT INTO gloss.question (subjects, question) VALUES (['s.raw.a.b.c'], 'q2')",
            Some("r5"),
        )
        .await
        .unwrap_err();
    assert_eq!(unread.code(), Some("not_a_name"));
}
