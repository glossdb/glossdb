//! The lake as the server opens it, and the two kinds of call.

use std::time::Duration;

use glossdb_core::{Call, Mark, call, open, read};
use glossdb_engine::{Caller, Code, Db, Limits, Row};

fn lake(dir: &tempfile::TempDir) -> Db {
    let limits = Limits {
        readers: 4,
        queue_wait: Duration::from_secs(5),
        deadline: Duration::from_secs(120),
        tries: 4,
    };
    let catalog = dir.path().join("catalog.ducklake");
    let data = dir.path().join("data/");
    open(
        &catalog.display().to_string(),
        &data.display().to_string(),
        limits,
    )
    .unwrap()
}

async fn rows(db: &Db, sql: &'static str) -> Vec<Row> {
    db.read(Caller::new(), move |s| s.rows(sql, &[]))
        .await
        .unwrap()
}

async fn write(
    db: &Db,
    actor: &str,
    reason: &str,
    sql: &str,
) -> Result<glossdb_core::Answer, glossdb_engine::Error> {
    let statements = db.pieces(sql)?.into_iter().map(|(text, _)| text).collect();
    let c = Call {
        actor: actor.into(),
        reason: reason.into(),
        id: "c".into(),
        statements,
    };
    db.write(move |s| call(s, &c, 4, &Mark::new(usize::MAX)))
        .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_lake_has_the_property_list_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let db = lake(&dir);
    assert_eq!(
        rows(&db, "SELECT count(*) AS n FROM gloss.property").await[0]["n"],
        18
    );
    assert!(rows(&db, "FROM gloss.unit").await.is_empty());
    assert!(rows(&db, "FROM gloss.fact_now").await.is_empty());
    db.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_writing_call_is_one_snapshot_with_who_and_why() {
    let dir = tempfile::tempdir().unwrap();
    let db = lake(&dir);
    let answer = write(&db, "agent:a", "why it was done", "CREATE SCHEMA s; CREATE TABLE s.t (a BIGINT, n VARCHAR); INSERT INTO s.t VALUES (1, 'x'), (2, NULL); COMMENT ON COLUMN s.t.n IS '{\"required\": true}'").await.unwrap();
    assert_eq!(answer.rows_changed[2], 2);
    let snapshot = answer.snapshot_id.unwrap();
    let commit = rows(
        &db,
        "SELECT snapshot_id, author, commit_message FROM lake.snapshots() ORDER BY snapshot_id",
    )
    .await;
    let of_call = commit
        .iter()
        .find(|r| r["snapshot_id"] == snapshot)
        .unwrap();
    assert_eq!(of_call["author"], "agent:a");
    assert_eq!(of_call["commit_message"], "why it was done");
    let fact = rows(&db, "SELECT property, author, reason FROM gloss.fact_now WHERE schema_name = 's' AND object_name = 't' AND column_name = 'n'").await;
    assert_eq!(fact.len(), 1);
    assert_eq!(fact[0]["property"], "required");
    assert_eq!(fact[0]["author"], "agent:a");
    db.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_error_stops_the_whole_call_and_names_its_statement() {
    let dir = tempfile::tempdir().unwrap();
    let db = lake(&dir);
    let before = rows(&db, "SELECT max(snapshot_id) AS last FROM lake.snapshots()").await;
    let error = write(
        &db,
        "agent:a",
        "a call that fails",
        "CREATE SCHEMA s; SELECT nothing_there FROM s.t",
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, Code::Statement);
    assert_eq!(error.statement, Some(2));
    assert!(error.engine.is_some());
    assert_eq!(
        rows(&db, "SELECT max(snapshot_id) AS last FROM lake.snapshots()").await,
        before
    );
    db.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reading_call_returns_rows_and_the_engine_stops_a_write_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let db = lake(&dir);
    write(
        &db,
        "agent:a",
        "set up",
        "CREATE SCHEMA s; CREATE TABLE s.t (a BIGINT); INSERT INTO s.t VALUES (1), (2)",
    )
    .await
    .unwrap();
    let last = rows(&db, "SELECT max(snapshot_id) AS last FROM lake.snapshots()").await;
    let ok = db
        .read(Caller::new(), |s| {
            read(
                s,
                &[
                    "CREATE TEMP TABLE x AS FROM s.t".to_string(),
                    "SELECT count(*) AS n FROM x".to_string(),
                ],
            )
        })
        .await
        .unwrap();
    assert_eq!(ok[1][0]["n"], 2);
    let stopped = db
        .read(Caller::new(), |s| {
            read(
                s,
                &[
                    "SELECT 1".to_string(),
                    "INSERT INTO s.t VALUES (3)".to_string(),
                ],
            )
        })
        .await
        .unwrap_err();
    assert_eq!(stopped.code, Code::Statement);
    assert_eq!(stopped.statement, Some(2));
    assert_eq!(
        rows(&db, "SELECT max(snapshot_id) AS last FROM lake.snapshots()").await,
        last
    );
    assert_eq!(rows(&db, "SELECT count(*) AS n FROM s.t").await[0]["n"], 2);
    db.close().await;
}
