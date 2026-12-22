//! The lake as the server opens it, and the two kinds of call.

mod common;
use common::{lake, lake_with, limits};
use glossdb_engine::Code;

const LAST: &str = "SELECT max(snapshot_id) AS last FROM lake.snapshots()";

#[tokio::test(flavor = "multi_thread")]
async fn a_new_lake_has_the_vocabulary_and_nothing_else() {
    let l = lake();
    assert_eq!(
        l.rows("SELECT count(*) AS n FROM gloss.vocabulary").await[0]["n"],
        29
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
        (&table["rows"], &table["rules_defined"]),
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
    // the row of the contract names the snapshot that stated its terms: who and why are that snapshot's
    let fact = l.rows("SELECT c.terms->'required'->>'basis' AS basis, n.author, n.commit_message FROM gloss.contract('s') c JOIN lake.snapshots() n USING (snapshot_id) WHERE c.object_name = 't' AND c.column_name = 'n'").await;
    assert_eq!(fact.len(), 1);
    assert_eq!(fact[0]["basis"], "measured");
    assert_eq!(fact[0]["author"], "agent:a");
    assert_eq!(fact[0]["commit_message"], "why it was done");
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
async fn a_reading_call_returns_rows_and_cannot_write_also_after_a_commit_of_its_own() {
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
    // a caller that ends the server's transaction is still not let through
    let stopped = l
        .read("COMMIT; INSERT INTO s.t VALUES (3)")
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
async fn calls_at_the_same_moment_all_commit() {
    use std::sync::Arc;
    use std::time::Duration;

    const WRITERS: usize = 8;
    // The last writer queues behind seven commits and their follow-up work. Give this
    // burst the server's admission wait even on a busy CI runner.
    let mut config = limits(120);
    config.wait = Duration::from_secs(30);
    let l = Arc::new(lake_with(config));
    l.write("agent:a", "a schema", "CREATE SCHEMA w")
        .await
        .unwrap();
    let start = Arc::new(tokio::sync::Barrier::new(WRITERS));
    let mut calls = Vec::new();
    for i in 0..WRITERS {
        let l = Arc::clone(&l);
        let start = Arc::clone(&start);
        calls.push(tokio::spawn(async move {
            let sql = format!("CREATE TABLE w.t{i} AS SELECT {i} AS a");
            start.wait().await;
            l.write("agent:a", "at once", &sql).await
        }));
    }
    let mut snapshots = std::collections::HashSet::new();
    for call in calls {
        let answer = call.await.unwrap().unwrap();
        assert!(answer.failed_after_call.is_empty(), "{answer:?}");
        let id = answer.snapshot_id.expect("each CREATE TABLE commits");
        assert!(snapshots.insert(id), "two writes claimed snapshot {id}");
    }
    assert_eq!(
        l.rows("FROM duckdb_tables() WHERE schema_name = 'w'")
            .await
            .len(),
        WRITERS
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_committed_call_is_answered_as_committed_when_the_work_after_it_is_stopped() {
    // a call may take two seconds
    let l = lake_with(limits(2));
    let said = l
        .write("agent:a", "a check that takes long to read",
               "CREATE SCHEMA c; CREATE SCHEMA c._checks; CREATE VIEW c._checks.slow AS SELECT count(*) AS n FROM range(100000000000) a, range(1000) b")
        .await
        .unwrap();
    assert!(said.snapshot_id.is_some());
    assert_eq!(said.failed_after_call.len(), 1);
    assert_eq!(said.failed_after_call[0]["kind"], "after the call");
    // a read of that check is stopped as well
    let read = l
        .lake
        .read(glossdb_engine::Caller::new(), "FROM gloss.checks('c')")
        .await;
    let e = read.unwrap_err();
    assert_eq!(e.code, glossdb_engine::Code::Deadline, "{e:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_result_too_big_is_an_error_and_its_pages_hold_every_row_once() {
    let l = lake();
    let all = "SELECT range AS k, repeat('x', 40) AS t FROM range(2000) ORDER BY k";
    let e = l
        .lake
        .read_for_caller(glossdb_engine::Caller::new(), all)
        .await;
    assert_eq!(e.unwrap_err().statement, Some(1));
    let mut seen = Vec::new();
    for offset in (0..2000).step_by(500) {
        let page = format!("{all} LIMIT 500 OFFSET {offset}");
        let read = l
            .lake
            .read_for_caller(glossdb_engine::Caller::new(), &page)
            .await;
        let rows = read.unwrap().remove(0);
        seen.extend(rows.iter().map(|r| {
            serde_json::from_str::<glossdb_engine::Row>(r.get()).unwrap()["k"]
                .as_i64()
                .unwrap()
        }));
    }
    assert_eq!(seen, (0..2000).collect::<Vec<i64>>());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_start_that_stopped_after_the_schema_is_finished_by_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let start = glossdb_engine::start::workspace(dir.path());
    // a start whose file fails leaves the schema and nothing in it
    let own = glossdb_engine::Own {
        schema: glossdb_core::OWN,
        fill: &|s| s.script("SELECT * FROM not_there"),
        memory: &|_| Ok(()),
        ready: &|_| Ok(()),
    };
    assert!(glossdb_engine::Db::open(&start, limits(120), &own).is_err());
    let lake = glossdb_core::Lake::open(&start, limits(120)).unwrap();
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
        "CREATE SCHEMA a; INSERT INTO a._gloss.schema_comment VALUES ('{\"specification\": \"x\"}');
         CREATE SCHEMA IF NOT EXISTS lake.\"b.c\"; INSERT INTO \"b.c\"._gloss.schema_comment VALUES ('{\"specification\": \"y\"}')",
    )
    .await
    .unwrap();
    // each is read by its name, a row with the snapshot that wrote it
    let a = l
        .rows("SELECT c.schema_name, c.comment->>'specification' AS asked_for, n.author FROM (SELECT 'a' AS schema_name, snapshot_id, * FROM a._gloss.schema_comment) c JOIN lake.snapshots() n USING (snapshot_id)")
        .await;
    assert_eq!(a.len(), 1);
    assert_eq!(a[0]["schema_name"], "a");
    assert_eq!(a[0]["author"], "agent:a");
    let b = l
        .rows("SELECT terms->'specification'->>'value' AS value, terms->'specification'->>'basis' AS basis FROM gloss.contract('b.c') WHERE object_name = ''")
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
    assert_eq!(parts.len(), 4);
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
    assert_eq!(l.rows("SELECT note FROM a._gloss.load").await.len(), 1);
    assert!(l.read("FROM b._gloss.load").await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn metadata_read_by_its_schema_as_a_value_gives_the_tables_rows_also_after_a_row_went() {
    let l = lake();
    l.write(
        "agent:a",
        "a schema",
        "CREATE SCHEMA a; INSERT INTO a._gloss.load VALUES ('x')",
    )
    .await
    .unwrap();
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
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_stays_open_through_a_remark_and_is_decided_in_its_schema_alone() {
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
        "not mine",
        "INSERT INTO a._gloss.remark VALUES ('q', 'ask whoever keeps the source')",
    )
    .await
    .unwrap();
    let open = l
        .rows("SELECT question_id, remarks[1].\"by\" AS said_by, len(remarks) AS n FROM gloss.questions('a') WHERE answer IS NULL")
        .await;
    assert_eq!(open.len(), 1);
    assert_eq!(open[0]["said_by"], "person:p");
    assert_eq!(open[0]["n"], 1);
    l.write(
        "person:o",
        "decided for one",
        "INSERT INTO a._gloss.decision (question_id, answer) VALUES ('q', 'this')",
    )
    .await
    .unwrap();
    // answered, it stays listed with the answer and who gave it; the other schema's is open
    let answered = l
        .rows("SELECT answer, answered_by FROM gloss.questions('a')")
        .await;
    assert_eq!(answered.len(), 1);
    assert_eq!(answered[0]["answer"], "this");
    assert_eq!(answered[0]["answered_by"], "person:o");
    let other = l.rows("SELECT answer FROM gloss.questions('b')").await;
    assert_eq!(other.len(), 1);
    assert!(other[0]["answer"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_keeps_every_column_and_every_digit() {
    let l = lake();
    let rows = l.rows("SELECT sum(x) AS s, 1.5::DECIMAL(5,2) AS d, 2::SMALLINT AS i, 'nan'::DOUBLE AS n, 0.5::DOUBLE AS f, \
                       1 AS k, 2 AS k, 3 AS K FROM (VALUES (1::BIGINT), (2)) t(x)").await;
    assert_eq!(rows[0]["s"], 3);
    // a decimal as the engine prints it, a number that is none as its text
    assert_eq!(rows[0]["d"], "1.50");
    assert_eq!(rows[0]["n"], "nan");
    assert_eq!(rows[0]["f"], 0.5);
    assert_eq!(rows[0]["i"], 2);
    // a name the result has again keeps its column, named as the engine names it in a subquery
    assert_eq!(rows[0]["k"], 1);
    assert_eq!(rows[0]["k_1"], 2);
    assert_eq!(rows[0]["K_2"], 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_init_file_takes_its_values_from_the_environment_and_closes_the_engine() {
    let dir = tempfile::tempdir().unwrap();
    // a value with a quote in it
    let root = format!("{}/it's/", dir.path().display());
    std::fs::create_dir(&root).unwrap();
    let outside = dir.path().join("f.csv");
    std::fs::write(&outside, "a\n1\n").unwrap();
    let file = "LOAD ducklake; ATTACH 'ducklake:' || ${ROOT} || 'c.ducklake' AS lake (DATA_PATH ${ROOT} || 'files/'); \
                SET allowed_directories = [${ROOT}]; SET enable_external_access = false; SET lock_configuration = true;";
    let init =
        glossdb_engine::start::filled(file, |name| (name == "ROOT").then(|| root.clone())).unwrap();
    let lake = glossdb_core::Lake::open(&init, limits(120)).unwrap();
    lake.write(
        "a",
        "a table",
        "CREATE SCHEMA s; CREATE TABLE s.t AS SELECT range AS k FROM range(5000)",
    )
    .await
    .unwrap();
    let refused = lake
        .read(
            glossdb_engine::Caller::new(),
            &format!("FROM read_csv('{}')", outside.display()),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.engine.as_deref(), Some("ConfigurationPermission"));
    assert!(
        lake.write("a", "open it again", "SET enable_external_access = true")
            .await
            .is_err()
    );
    let missing = glossdb_engine::start::filled("${A} ${B} ${A} ${C}", |name| {
        (name == "B").then(|| "b".to_string())
    });
    assert_eq!(missing.unwrap_err(), ["A", "C"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn json_is_sent_as_it_is_stored() {
    let l = lake();
    let sql = r#"SELECT '{"b": 1.50, "a": [12345678901234567890123]}'::JSON AS j, '{"a": 1}' AS t, 1.50::DECIMAL(9,2) AS d"#;
    let caller = glossdb_engine::Caller::new();
    let read = l.lake.read_for_caller(caller, sql).await.unwrap();
    assert_eq!(
        read[0][0].get(),
        r#"{"j":{"b": 1.50, "a": [12345678901234567890123]},"t":"{\"a\": 1}","d":"1.50"}"#
    );
    // what the engine takes for JSON and JSON does not know is the engine's text, and the read stands
    let sql = r#"SELECT '{"a": NaN}'::JSON AS j, '[1,]'::JSON AS k"#;
    let caller = glossdb_engine::Caller::new();
    let read = l.lake.read_for_caller(caller, sql).await.unwrap();
    assert_eq!(read[0][0].get(), r#"{"j":"{\"a\": NaN}","k":"[1,]"}"#);
}
