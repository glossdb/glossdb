//! The lake as the server opens it, and the two kinds of call.

mod common;
use common::lake;
use glossdb_engine::Code;

const LAST: &str = "SELECT max(snapshot_id) AS last FROM lake.snapshots()";

#[tokio::test(flavor = "multi_thread")]
async fn a_new_lake_has_the_property_list_and_nothing_else() {
    let l = lake();
    assert_eq!(
        l.rows("SELECT count(*) AS n FROM gloss.property").await[0]["n"],
        19
    );
    assert!(l.rows("FROM gloss.build_state").await.is_empty());
    assert!(l.rows("FROM gloss.fact_now").await.is_empty());
    l.lake.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_writing_call_is_one_snapshot_with_who_and_why() {
    let l = lake();
    let answer = l.write("agent:a", "why it was done", "CREATE SCHEMA s; CREATE TABLE s.t (a BIGINT, n VARCHAR); INSERT INTO s.t VALUES (1, 'x'), (2, NULL); COMMENT ON COLUMN s.t.n IS '{\"required\": true}'").await.unwrap();
    assert_eq!(answer.rows_changed.len(), 1);
    assert_eq!(answer.rows_changed[0]["statement"], 3);
    assert_eq!(answer.rows_changed[0]["rows"], 2);
    // the table the call touched: its rows and the filters stated on it
    let table = &answer.state_after_call.tables[0];
    assert_eq!(
        (&table["rows"], &table["filters_stated"]),
        (&2.into(), &1.into())
    );
    let snapshot = answer.snapshot_id.unwrap();
    let commit = l
        .rows(
            "SELECT snapshot_id, author, commit_message FROM lake.snapshots() ORDER BY snapshot_id",
        )
        .await;
    let of_call = commit
        .iter()
        .find(|r| r["snapshot_id"] == snapshot)
        .unwrap();
    assert_eq!(of_call["author"], "agent:a");
    assert_eq!(of_call["commit_message"], "why it was done");
    let fact = l.rows("SELECT property, author, reason FROM gloss.fact_now WHERE schema_name = 's' AND object_name = 't' AND column_name = 'n'").await;
    assert_eq!(fact.len(), 1);
    assert_eq!(fact[0]["property"], "required");
    assert_eq!(fact[0]["author"], "agent:a");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_error_stops_the_whole_call_and_names_its_statement() {
    let l = lake();
    let before = l.rows(LAST).await;
    let error = l
        .write(
            "agent:a",
            "a call that fails",
            "CREATE SCHEMA s; SELECT nothing_there FROM s.t",
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, Code::Statement);
    assert_eq!(error.statement, Some(2));
    assert!(error.engine.is_some());
    assert_eq!(l.rows(LAST).await, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reading_call_returns_rows_and_the_engine_stops_a_write_in_it() {
    let l = lake();
    l.write(
        "agent:a",
        "set up",
        "CREATE SCHEMA s; CREATE TABLE s.t (a BIGINT); INSERT INTO s.t VALUES (1), (2)",
    )
    .await
    .unwrap();
    let last = l.rows(LAST).await;
    let ok = l
        .read("CREATE TEMP TABLE x AS FROM s.t; SELECT count(*) AS n FROM x")
        .await
        .unwrap();
    assert_eq!(ok[1][0]["n"], 2);
    let stopped = l
        .read("SELECT 1; INSERT INTO s.t VALUES (3)")
        .await
        .unwrap_err();
    assert_eq!(stopped.code, Code::Statement);
    assert_eq!(stopped.statement, Some(2));
    assert_eq!(l.rows(LAST).await, last);
    assert_eq!(l.rows("SELECT count(*) AS n FROM s.t").await[0]["n"], 2);
}
