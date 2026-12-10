//! The lake as the server opens it, and the two kinds of call.

mod common;
use common::lake;
use glossdb_engine::Code;

const LAST: &str = "SELECT max(snapshot_id) AS last FROM lake.snapshots()";

#[tokio::test(flavor = "multi_thread")]
async fn a_new_lake_has_the_vocabulary_and_nothing_else() {
    let l = lake();
    assert_eq!(
        l.rows("SELECT count(*) AS n FROM gloss.vocabulary").await[0]["n"],
        28
    );
    assert!(
        l.rows("FROM gloss.objects WHERE schema_name <> 'gloss'")
            .await
            .is_empty()
    );
    assert!(
        l.rows("FROM gloss.schemas WHERE schema_name NOT IN ('gloss', 'main')")
            .await
            .is_empty()
    );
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
    let fact = l.rows("SELECT property, author, reason FROM gloss.facts('s') WHERE object_name = 't' AND column_name = 'n'").await;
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

#[tokio::test(flavor = "multi_thread")]
async fn a_caller_that_commits_itself_writes_once_and_under_its_name() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "ends with a commit",
        "INSERT INTO s.t VALUES (60, 'x', 1); COMMIT; INSERT INTO s.t VALUES (61, 'y', 1)",
    )
    .await
    .unwrap();
    let rows = l.rows("SELECT k FROM s.t WHERE k >= 60 ORDER BY k").await;
    assert_eq!(rows.len(), 2);
    let authors = l
        .rows("SELECT DISTINCT author FROM lake.snapshots() WHERE changes::VARCHAR LIKE '%insert%' AND commit_message = 'ends with a commit'")
        .await;
    assert_eq!(authors.len(), 1);
    assert_eq!(authors[0]["author"], "agent:a");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reading_call_that_commits_still_cannot_write() {
    let l = lake();
    l.source().await;
    let e = l
        .read("COMMIT; INSERT INTO s.t VALUES (70, 'r', 1)")
        .await
        .unwrap_err();
    assert_eq!(e.code, glossdb_engine::Code::Statement);
    assert_eq!(e.statement, Some(2));
    assert_eq!(l.rows("FROM s.t WHERE k = 70").await.len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_write_at_once() {
    let l = std::sync::Arc::new(lake());
    l.write("agent:a", "a schema", "CREATE SCHEMA w")
        .await
        .unwrap();
    let mut calls = Vec::new();
    for i in 0..8 {
        let l = std::sync::Arc::clone(&l);
        calls.push(tokio::spawn(async move {
            let sql = format!("CREATE TABLE w.t{i} AS SELECT {i} AS a");
            l.write("agent:a", "at once", &sql)
                .await
                .map(|a| a.failed_after_call)
        }));
    }
    for call in calls {
        assert_eq!(call.await.unwrap().unwrap().len(), 0);
    }
    assert_eq!(
        l.rows("FROM duckdb_tables() WHERE schema_name = 'w'")
            .await
            .len(),
        8
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_committed_call_is_answered_as_committed_when_the_work_after_it_is_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let limits = glossdb_engine::Limits {
        connections: 4,
        wait: std::time::Duration::from_secs(5),
        deadline: std::time::Duration::from_secs(2),
        answer_rows: 1000,
        answer_chars: 60_000,
    };
    let catalog = dir.path().join("catalog.ducklake").display().to_string();
    let data = dir.path().join("data/").display().to_string();
    let lake = glossdb_core::Lake::open(&catalog, &data, limits).unwrap();
    let said = lake
        .write("agent:a", "a check that takes long to read",
               "CREATE SCHEMA c; CREATE SCHEMA c._checks; CREATE VIEW c._checks.slow AS SELECT count(*) AS n FROM range(100000000000) a, range(1000) b;
                COMMENT ON VIEW c._checks.slow IS '{\"check\": {\"rule\": \"r\", \"severity\": \"major\"}}'")
        .await
        .unwrap();
    assert!(said.snapshot_id.is_some());
    assert_eq!(said.failed_after_call.len(), 1);
    assert_eq!(said.failed_after_call[0]["kind"], "after the call");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reading_call_answers_a_caller_up_to_a_count_and_a_size_and_says_what_it_cut() {
    let l = lake();
    let sql = "SELECT range AS k FROM range(5000); SELECT 1 AS one; SELECT repeat('x', 30000) AS t FROM range(5)";
    let read = l
        .lake
        .read_for_caller(glossdb_engine::Caller::new(), sql)
        .await
        .unwrap();
    assert_eq!(read.results[0].len(), 1000);
    assert_eq!(read.results[1].len(), 1);
    assert_eq!(read.results[2].len(), 1);
    let cut: Vec<i64> = read
        .cut
        .iter()
        .map(|c| c["statement"].as_i64().unwrap())
        .collect();
    assert_eq!(cut, [1, 3]);
    // the server's own reads take every row
    assert_eq!(
        l.rows("SELECT range AS k FROM range(5000)").await.len(),
        5000
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_start_that_stopped_after_the_schema_is_finished_by_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = dir.path().join("catalog.ducklake").display().to_string();
    let data = dir.path().join("data/").display().to_string();
    let limits = || glossdb_engine::Limits {
        connections: 2,
        wait: std::time::Duration::from_secs(5),
        deadline: std::time::Duration::from_secs(120),
        answer_rows: 1000,
        answer_chars: 60_000,
    };
    // a start whose file fails leaves the schema and nothing in it
    let own = glossdb_engine::Own {
        schema: glossdb_core::OWN,
        fill: &|s| s.script("SELECT * FROM not_there"),
        functions: &[],
        memory: "",
        ready: &|_| Ok(()),
    };
    assert!(glossdb_engine::Db::open(&catalog, &data, limits(), &own).is_err());
    let lake = glossdb_core::Lake::open(&catalog, &data, limits()).unwrap();
    let rows = lake
        .read(
            glossdb_engine::Caller::new(),
            "SELECT count(*) AS n FROM gloss.vocabulary",
        )
        .await
        .unwrap();
    assert!(rows[0][0]["n"].as_i64().unwrap() > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_schema_takes_the_metadata_about_it_in_the_call_that_makes_it() {
    let l = lake();
    l.write(
        "agent:a",
        "two contracts",
        "CREATE SCHEMA a; INSERT INTO a._gloss.schema_comment VALUES ('{\"purpose\": \"x\"}');
         CREATE SCHEMA IF NOT EXISTS lake.\"b.c\"; INSERT INTO \"b.c\"._gloss.schema_comment VALUES ('{\"purpose\": \"y\"}')",
    )
    .await
    .unwrap();
    // each is read by its name, a row with the snapshot that wrote it
    let a = l
        .rows("SELECT c.schema_name, c.comment->>'purpose' AS purpose, n.author FROM (SELECT 'a' AS schema_name, snapshot_id, * FROM a._gloss.schema_comment) c JOIN lake.snapshots() n USING (snapshot_id)")
        .await;
    assert_eq!(a.len(), 1);
    assert_eq!(a[0]["schema_name"], "a");
    assert_eq!(a[0]["author"], "agent:a");
    let b = l
        .rows("SELECT property, value->>'$' AS value, basis FROM gloss.facts('b.c')")
        .await;
    assert_eq!(b.len(), 1);
    assert_eq!(b[0]["value"], "y");
    assert_eq!(b[0]["basis"], "assumed");
    // a part of a schema is no source or contract: it gets none
    l.write("agent:a", "a part", "CREATE SCHEMA a._checks")
        .await
        .unwrap();
    let parts = l
        .rows("SELECT schema_name, part FROM gloss.schemas WHERE schema_name = 'a' ORDER BY 2")
        .await;
    assert_eq!(parts.len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_schema_takes_its_metadata_along_and_leaves_the_others() {
    let l = lake();
    l.write(
        "agent:a",
        "two schemas",
        "CREATE SCHEMA a; CREATE SCHEMA b; INSERT INTO a._gloss.load VALUES ('x'); INSERT INTO b._gloss.load VALUES ('y')",
    )
    .await
    .unwrap();
    let dropped = l
        .write("agent:a", "one goes", "DROP SCHEMA b CASCADE")
        .await
        .unwrap();
    assert!(
        dropped.failed_after_call.is_empty(),
        "{:?}",
        dropped.failed_after_call
    );
    let loads = l.rows("SELECT note FROM a._gloss.load").await;
    assert_eq!(loads.len(), 1);
    // the read that takes the schema and the table named directly give the same rows, also after a row went
    l.write(
        "agent:a",
        "two more, one taken back",
        "INSERT INTO a._gloss.load VALUES ('y'), ('z'); DELETE FROM a._gloss.load WHERE note = 'x'",
    )
    .await
    .unwrap();
    let same = l
        .rows("SELECT (SELECT list((snapshot_id, rowid, note) ORDER BY rowid) FROM gloss._lib.rows('a', 'load')) = (SELECT list((snapshot_id, rowid, note) ORDER BY rowid) FROM a._gloss.load) AS same, (SELECT count(*) FROM a._gloss.load) AS n")
        .await;
    assert_eq!(same[0]["same"], true);
    assert_eq!(same[0]["n"], 2);
    assert!(l.read("FROM b._gloss.load").await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_is_asked_in_one_schema_and_decided_there() {
    let l = lake();
    l.write(
        "agent:a",
        "the same id in two schemas",
        "CREATE SCHEMA a; CREATE SCHEMA b;
         INSERT INTO a._gloss.question (question_id, subjects, question) VALUES ('q', [['a', 't']], 'which?');
         INSERT INTO b._gloss.question (question_id, subjects, question) VALUES ('q', [['b', 't']], 'which?')",
    )
    .await
    .unwrap();
    l.write(
        "person:p",
        "decided for one",
        "INSERT INTO a._gloss.decision (question_id, answer) VALUES ('q', 'this')",
    )
    .await
    .unwrap();
    assert!(l.rows("FROM gloss.open_questions('a')").await.is_empty());
    assert_eq!(l.rows("FROM gloss.open_questions('b')").await.len(), 1);
}
