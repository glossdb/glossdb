//! The lake as the server opens it, and the two kinds of call.

mod common;
use common::{lake, lake_with, limits, paths};
use glossdb_engine::Code;

const LAST: &str = "SELECT max(snapshot_id) AS last FROM lake.snapshots()";

#[tokio::test(flavor = "multi_thread")]
async fn a_new_lake_has_the_vocabulary_and_nothing_else() {
    let l = lake();
    assert_eq!(
        l.rows("SELECT count(*) AS n FROM gloss.vocabulary").await[0]["n"],
        30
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
    // a call may take two seconds
    let l = lake_with(limits(2));
    let said = l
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
    let (catalog, data) = paths(&dir);
    // a start whose file fails leaves the schema and nothing in it
    let own = glossdb_engine::Own {
        schema: glossdb_core::OWN,
        fill: &|s| s.script("SELECT * FROM not_there"),
        functions: &[],
        memory: "",
        ready: &|_| Ok(()),
    };
    assert!(
        glossdb_engine::Db::open(&glossdb_engine::attach(&catalog, &data), limits(120), &own)
            .is_err()
    );
    let lake =
        glossdb_core::Lake::open(&glossdb_engine::attach(&catalog, &data), limits(120)).unwrap();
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
        .rows("SELECT property, value->>'$' AS value, decided, measured FROM gloss.facts('b.c')")
        .await;
    assert_eq!(b.len(), 1);
    assert_eq!(b[0]["value"], "y");
    assert_eq!(b[0]["decided"], false);
    assert_eq!(b[0]["measured"], false);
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
        .rows("SELECT question_id, remarks[1].\"by\" AS said_by, len(remarks) AS n FROM gloss.open_questions('a')")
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
    assert!(l.rows("FROM gloss.open_questions('a')").await.is_empty());
    assert_eq!(l.rows("FROM gloss.open_questions('b')").await.len(), 1);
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
async fn a_start_file_loads_attaches_and_closes_the_engine_at_every_start() {
    let dir = tempfile::tempdir().unwrap();
    let (catalog, data) = paths(&dir);
    let outside = tempfile::tempdir().unwrap();
    let file = outside.path().join("f.csv");
    std::fs::write(&file, "a\n1\n").unwrap();
    // an extension loaded, then the engine closed to everything but the lake's own folder; a closed engine
    // loads nothing more and attaches no catalog elsewhere: the file does both before, as the engine's own
    // guide says, and the server finds the lake attached. The places come from the environment, as a
    // deployment's secrets do: a variable while the file runs
    let init = glossdb_engine::with_environment(
        "LOAD ducklake; INSTALL spatial; LOAD spatial; \
         ATTACH 'ducklake:' || getvariable('T_CATALOG') AS lake (DATA_PATH getvariable('T_DATA')); \
         SET allowed_directories = [getvariable('T_ROOT')]; SET enable_external_access = false; \
         SET lock_configuration = true;",
        [
            ("T_CATALOG".to_string(), catalog),
            ("T_DATA".to_string(), data),
            ("T_ROOT".to_string(), format!("{}/", dir.path().display())),
        ]
        .into_iter(),
    );
    let lake = glossdb_core::Lake::open(&init, limits(120)).unwrap();
    lake.write(
        "a",
        "a view on a function of the extension",
        "CREATE SCHEMA s; CREATE VIEW s.p AS SELECT ST_X(ST_Point(1, 2)) AS x",
    )
    .await
    .unwrap();
    lake.close().await;
    drop(lake);
    let lake = glossdb_core::Lake::open(&init, limits(120)).unwrap();
    let rows = lake
        .read(glossdb_engine::Caller::new(), "SELECT x FROM s.p")
        .await
        .unwrap();
    assert_eq!(rows[0][0]["x"], 1.0);
    let rows = lake
        .read(
            glossdb_engine::Caller::new(),
            "SELECT getvariable('T_DATA') AS v",
        )
        .await
        .unwrap();
    assert!(rows[0][0]["v"].is_null());
    let read = format!("FROM read_csv('{}')", file.display());
    let refused = lake
        .read(glossdb_engine::Caller::new(), &read)
        .await
        .unwrap_err();
    assert_eq!(refused.engine.as_deref(), Some("ConfigurationPermission"));
    assert!(
        lake.write("a", "open it again", "SET enable_external_access = true")
            .await
            .is_err()
    );
}
