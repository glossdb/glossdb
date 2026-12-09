//! A source: its files land in tables, on a load and when its build view changes.

mod common;
use common::lake;

#[tokio::test(flavor = "multi_thread")]
async fn a_load_fills_the_sources_table() {
    let l = lake();
    l.source().await;
    let rows = l.rows("SELECT k, n, v FROM s.t ORDER BY k").await;
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["n"], "a");
    assert!(rows[1]["v"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_delivery_updates_inserts_and_deletes_by_the_key() {
    let l = lake();
    l.source().await;
    l.load("k,n,v\n1,a,0.2\n2,b,0.05\n4,d,0.3\n").await;
    let rows = l.rows("SELECT k, v FROM s.t ORDER BY k").await;
    let keys: Vec<i64> = rows.iter().map(|r| r["k"].as_i64().unwrap()).collect();
    assert_eq!(keys, [1, 2, 4]);
    assert_eq!(rows[1]["v"], 0.05);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_that_is_appended_keeps_the_rows_it_had() {
    let l = lake();
    let file = l.file("r.csv", "k,v\n1,10\n");
    l.write("agent:a", "an appended source", &format!(
        "CREATE SCHEMA r;
         INSERT INTO r._gloss.schema_comment VALUES ('{{\"source\": {{\"location\": \"here\", \"delivery\": \"append\"}}}}'); CREATE SCHEMA r._build;
         CREATE VIEW r._build.t AS FROM read_csv('{file}');
         COMMENT ON VIEW r._build.t IS '{{\"table\": [\"r\", \"t\"]}}';
         INSERT INTO r._gloss.load VALUES ('first')")).await.unwrap();
    l.file("r.csv", "k,v\n2,20\n");
    l.write(
        "person:p",
        "a delivery",
        "INSERT INTO r._gloss.load VALUES ('second')",
    )
    .await
    .unwrap();
    assert_eq!(l.rows("SELECT count(*) AS n FROM r.t").await[0]["n"], 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_patch_changes_and_adds_rows_and_keeps_the_rows_its_file_does_not_hold() {
    let l = lake();
    let file = l.file("r.csv", "k,v\n1,10\n2,20\n");
    l.write("agent:a", "a patched source", &format!(
        "CREATE SCHEMA r;
         INSERT INTO r._gloss.schema_comment VALUES ('{{\"source\": {{\"location\": \"here\", \"delivery\": \"patch\"}}}}'); CREATE SCHEMA r._build;
         CREATE VIEW r._build.t AS FROM read_csv('{file}');
         COMMENT ON VIEW r._build.t IS '{{\"table\": [\"r\", \"t\"], \"key\": [\"k\"]}}';
         INSERT INTO r._gloss.load VALUES ('first')")).await.unwrap();
    l.file("r.csv", "k,v\n2,25\n3,30\n");
    l.write(
        "person:p",
        "a delivery",
        "INSERT INTO r._gloss.load VALUES ('second')",
    )
    .await
    .unwrap();
    let rows = l.rows("SELECT k, v FROM r.t ORDER BY k").await;
    let values: Vec<i64> = rows.iter().map(|r| r["v"].as_i64().unwrap()).collect();
    assert_eq!(values, [10, 25, 30]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_delivery_that_repeats_its_key_is_not_loaded() {
    let l = lake();
    let file = l.file("r.csv", "k,v\n7,1\n7,2\n");
    let answer = l.write("agent:a", "a source", &format!(
        "CREATE SCHEMA r;
         INSERT INTO r._gloss.schema_comment VALUES ('{{\"source\": {{\"location\": \"here\", \"delivery\": \"full\"}}}}'); CREATE SCHEMA r._build;
         CREATE VIEW r._build.t AS FROM read_csv('{file}');
         COMMENT ON VIEW r._build.t IS '{{\"table\": [\"r\", \"t\"], \"key\": [\"k\"]}}';
         INSERT INTO r._gloss.load VALUES ('first')")).await.unwrap();
    assert_eq!(answer.failed_after_call.len(), 1);
    // the error names the read that lists the keys, and that read runs as it stands
    let error = answer.failed_after_call[0]["error"].as_str().unwrap();
    let read = &error[error.find("FROM gloss.key_repeats").unwrap()..];
    let repeats = l.rows(read.lines().next().unwrap()).await;
    assert_eq!(repeats.len(), 1);
    assert_eq!(repeats[0]["rows"], 2);
    assert!(
        l.rows("SELECT 1 AS x FROM gloss.object WHERE live AND schema_name = 'r' AND part = '' AND object_name = 't'")
            .await
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_is_told_what_failed_where_the_server_worked_after_it_and_not_elsewhere() {
    let l = lake();
    let file = l.file("r.csv", "k,v\n7,1\n7,2\n");
    let failed = l.write("agent:a", "a source", &format!(
        "CREATE SCHEMA r;
         INSERT INTO r._gloss.schema_comment VALUES ('{{\"source\": {{\"location\": \"here\", \"delivery\": \"full\"}}}}'); CREATE SCHEMA r._build;
         CREATE VIEW r._build.t AS FROM read_csv('{file}');
         COMMENT ON VIEW r._build.t IS '{{\"table\": [\"r\", \"t\"], \"key\": [\"k\"]}}';
         INSERT INTO r._gloss.load VALUES ('first')")).await.unwrap();
    assert_eq!(failed.failed_after_call.len(), 1);
    // a call about another source: the server does not work on `r`, and the answer does not name it
    let other = l.source().await;
    assert!(other.failed_after_call.is_empty());
    // the failure still stands and is read by the source's name
    let stands = l
        .rows("SELECT kind FROM gloss.result_now('r') WHERE error IS NOT NULL")
        .await;
    assert_eq!(stands.len(), 1);
    // a call that asks for the load again is told again
    let again = l
        .write(
            "person:p",
            "again",
            "INSERT INTO r._gloss.load VALUES ('second')",
        )
        .await
        .unwrap();
    assert_eq!(again.failed_after_call.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_that_repeats_its_key_stops_the_load_and_leaves_the_table() {
    let l = lake();
    l.source().await;
    let answer = l.load("k,n,v\n1,a,0.2\n7,x,1\n7,y,2\n").await;
    assert_eq!(answer.failed_after_call.len(), 1);
    assert!(
        answer.failed_after_call[0]["error"]
            .as_str()
            .unwrap()
            .contains("more than once")
    );
    assert_eq!(l.rows("SELECT count(*) AS n FROM s.t").await[0]["n"], 3);
    let corrected = l.load("k,n,v\n1,a,0.2\n7,x,1\n").await;
    assert!(corrected.failed_after_call.is_empty());
    assert_eq!(l.rows("SELECT count(*) AS n FROM s.t").await[0]["n"], 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_with_a_new_column_adds_it_to_the_table() {
    let l = lake();
    l.source().await;
    l.load("k,n,v,w\n1,a,0.2,x\n2,b,,y\n3,c,0.1,x\n").await;
    let rows = l.rows("SELECT k, w FROM s.t ORDER BY k").await;
    assert_eq!(rows[1]["w"], "y");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_is_read_on_a_load_or_when_the_build_view_changes_not_on_a_comment() {
    let l = lake();
    l.source().await;
    let file = l.file("t.csv", "k,n,v\n1,a,0.2\n");
    l.write(
        "agent:a",
        "a fact",
        "COMMENT ON COLUMN s.t.v IS '{\"unit\": \"u\"}'",
    )
    .await
    .unwrap();
    assert_eq!(l.rows("SELECT count(*) AS n FROM s.t").await[0]["n"], 3);
    l.write(
        "agent:a",
        "the view reads fewer columns",
        &format!("CREATE OR REPLACE VIEW s._build.t AS SELECT k, n, v FROM read_csv('{file}')"),
    )
    .await
    .unwrap();
    assert_eq!(l.rows("SELECT count(*) AS n FROM s.t").await[0]["n"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_that_records_a_question_starts_no_work() {
    let l = lake();
    l.source().await;
    let answer = l.write("agent:a", "only a person knows", "INSERT INTO s._gloss.question (question_id, subjects, question) VALUES ('q1', [['s', 't', 'v']], 'which unit?')").await.unwrap();
    assert_eq!(answer.passes, 1);
    assert_eq!(
        l.rows("SELECT count(*) AS n FROM gloss.question_open('s')")
            .await[0]["n"],
        1
    );
    l.write(
        "person:p",
        "decided",
        "INSERT INTO s._gloss.decision (question_id, answer) VALUES ('q1', 'u')",
    )
    .await
    .unwrap();
    assert_eq!(
        l.rows("SELECT count(*) AS n FROM gloss.question_open('s')")
            .await[0]["n"],
        0
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_load_answers_with_the_rows_of_its_tables_and_an_output_that_cannot_be_read_with_the_error()
 {
    let l = lake();
    l.source().await;
    let loaded = l.load("k,n,v\n1,a,0.2\n2,b,0.3\n").await;
    let tables = &loaded.state_after_call.tables;
    assert_eq!(tables.len(), 1, "{tables:?}");
    assert_eq!(tables[0]["rows"], 2);
    // a view the engine accepts and cannot read to the end: the answer carries the engine's error
    let made = l
        .write(
            "agent:a",
            "an output",
            "CREATE SCHEMA c; CREATE VIEW c.out AS SELECT k, n::BIGINT AS n FROM s.t",
        )
        .await
        .unwrap();
    let out = &made.state_after_call.tables;
    assert!(out.iter().any(|t| t.contains_key("error")), "{out:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_load_answers_which_rows_came_went_and_changed_and_in_which_columns() {
    let l = lake();
    l.source().await;
    let answer = l.load("k,n,v\n1,a,0.2\n2,b,0.05\n4,d,0.3\n").await;
    let changed = &answer.state_after_call.load_changed;
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert_eq!(changed[0]["table"], "s.t");
    assert_eq!(changed[0]["rows_came"], 1);
    assert_eq!(changed[0]["rows_went"], 1);
    assert_eq!(changed[0]["rows_changed"], 1);
    assert_eq!(changed[0]["columns_changed"]["v"], 1);
    // the read the answer names sets what came against what stood
    let read = changed[0]["read"].as_str().unwrap();
    let lines = l.rows(read).await;
    assert!(
        lines.iter().any(|r| r["column_name"] == "n"
            && r["line"] == "share of a value"
            && r["value"] == "d"),
        "{lines:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_that_changes_no_row_answers_that_nothing_came() {
    let l = lake();
    l.source().await;
    let answer = l.load("k,n,v\n1,a,0.2\n2,b,\n3,c,0.1\n").await;
    let changed = &answer.state_after_call.load_changed;
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert_eq!(changed[0]["rows_came"], 0);
    assert!(changed[0].get("read").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_row_with_an_empty_key_is_matched_and_not_added_again() {
    let l = lake();
    l.source().await;
    l.load("k,n,v\n1,a,0.2\n,x,1\n").await;
    l.load("k,n,v\n1,a,0.2\n,x,2\n").await;
    let rows = l.rows("SELECT v FROM s.t WHERE k IS NULL").await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["v"], 2.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_appended_source_shows_a_key_that_repeats_in_its_row_view() {
    let l = lake();
    let file = l.file("r.csv", "k,v\n1,10\n");
    l.write("agent:a", "an appended source", &format!(
        "CREATE SCHEMA r;
         INSERT INTO r._gloss.schema_comment VALUES ('{{\"source\": {{\"location\": \"here\", \"delivery\": \"append\"}}}}'); CREATE SCHEMA r._build; CREATE SCHEMA r._checks;
         CREATE VIEW r._build.t AS FROM read_csv('{file}');
         COMMENT ON VIEW r._build.t IS '{{\"table\": [\"r\", \"t\"], \"key\": [\"k\"]}}';
         INSERT INTO r._gloss.load VALUES ('first')")).await.unwrap();
    let again = l
        .write(
            "person:p",
            "the same file once more",
            "INSERT INTO r._gloss.load VALUES ('second')",
        )
        .await
        .unwrap();
    let broken = &again.state_after_call.filters_broken;
    assert!(
        broken
            .iter()
            .any(|r| r["table"] == "r.t" && r["filter"] == "key: repeats" && r["rows"] == 2),
        "{:?}",
        again.state_after_call
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_table_of_its_key_alone_takes_a_full_delivery() {
    let l = lake();
    let file = l.file("l.csv", "a,b\n1,10\n2,20\n");
    l.write("agent:a", "a link table", &format!(
        "CREATE SCHEMA s;
         INSERT INTO s._gloss.schema_comment VALUES ('{{\"source\": {{\"location\": \"here\", \"delivery\": \"full\"}}}}'); CREATE SCHEMA s._build; CREATE SCHEMA s._checks;
         CREATE VIEW s._build.l AS FROM read_csv('{file}');
         COMMENT ON VIEW s._build.l IS '{{\"table\": [\"s\", \"l\"], \"key\": [\"a\", \"b\"]}}';
         INSERT INTO s._gloss.load VALUES ('first')")).await.unwrap();
    l.file("l.csv", "a,b\n1,10\n3,30\n");
    l.write(
        "person:p",
        "a delivery",
        "INSERT INTO s._gloss.load VALUES ('second')",
    )
    .await
    .unwrap();
    let rows = l.rows("SELECT a FROM s.l ORDER BY a").await;
    assert_eq!(
        rows.iter()
            .map(|r| r["a"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        [1, 3]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_of_the_wrong_shape_shows_red_and_later_calls_go_on() {
    let l = lake();
    l.source().await;
    let said = l
        .write(
            "agent:a",
            "a key as a text",
            "COMMENT ON TABLE s.t IS '{\"key\": \"k\"}'",
        )
        .await
        .unwrap();
    assert_eq!(said.state_after_call.facts_not_understood.len(), 1);
    l.write("agent:a", "a later call", "CREATE TABLE s.other (a INT)")
        .await
        .unwrap();
    assert_eq!(l.rows("FROM s.other").await.len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_and_a_list_of_values_compare_numbers_as_numbers() {
    let l = lake();
    l.write("agent:a", "a table", "CREATE SCHEMA s; CREATE SCHEMA s._checks;
         CREATE TABLE s.t AS SELECT * FROM (VALUES (1, 1.00::DECIMAL(6,2), 3), (2, 4.00, 1)) x(k, d, q);
         COMMENT ON COLUMN s.t.d IS '{\"allowed_values\": [1, 2, 3]}';
         COMMENT ON COLUMN s.t.q IS '{\"maximum\": 2.5, \"minimum\": 1.4}'").await.unwrap();
    let rows = l
        .rows("SELECT k, breaks::VARCHAR AS b FROM s._checks.t_checked ORDER BY k")
        .await;
    assert_eq!(rows[0]["b"], "['q: maximum']");
    assert_eq!(rows[1]["b"], "['d: allowed_values', 'q: minimum']");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sum_and_a_decimal_are_answered_as_numbers() {
    let l = lake();
    let rows = l.rows("SELECT sum(x) AS s, 1.5::DECIMAL(5,2) AS d, 2::SMALLINT AS i FROM (VALUES (1::BIGINT), (2)) t(x)").await;
    assert_eq!(rows[0]["s"], 3);
    assert_eq!(rows[0]["d"], 1.5);
    assert_eq!(rows[0]["i"], 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delivered_value_that_does_not_fit_the_columns_type_stops_the_load_and_leaves_the_table()
{
    let l = lake();
    let file = l.file("n.csv", "k,v\n1,1\n2,2\n");
    l.write("agent:a", "a source", &format!(
        "CREATE SCHEMA s;
         INSERT INTO s._gloss.schema_comment VALUES ('{{\"source\": {{\"location\": \"here\", \"delivery\": \"full\"}}}}'); CREATE SCHEMA s._build; CREATE SCHEMA s._checks;
         CREATE VIEW s._build.n AS FROM read_csv('{file}');
         COMMENT ON VIEW s._build.n IS '{{\"table\": [\"s\", \"n\"], \"key\": [\"k\"]}}';
         INSERT INTO s._gloss.load VALUES ('first')")).await.unwrap();
    // whole numbers again, and a value the column holds as it is: both load
    l.file("n.csv", "k,v\n1,1\n2,5\n");
    let said = l
        .write(
            "person:p",
            "a delivery",
            "INSERT INTO s._gloss.load VALUES ('second')",
        )
        .await
        .unwrap();
    assert_eq!(said.failed_after_call.len(), 0);
    l.file("n.csv", "k,v\n1,1.5\n2,2.4\n");
    let said = l
        .write(
            "person:p",
            "a delivery",
            "INSERT INTO s._gloss.load VALUES ('third')",
        )
        .await
        .unwrap();
    assert_eq!(said.failed_after_call.len(), 1);
    let rows = l.rows("SELECT v FROM s.n ORDER BY k").await;
    assert_eq!(
        rows.iter()
            .map(|r| r["v"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        [1, 5]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_the_table_no_longer_has_stops_the_load_and_leaves_the_table() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "a rename",
        "ALTER TABLE s.t RENAME COLUMN k TO id",
    )
    .await
    .unwrap();
    let said = l.load("k,n,v\n1,a,0.2\n2,b,\n3,c,0.1\n").await;
    assert_eq!(said.failed_after_call.len(), 1);
    assert_eq!(l.rows("FROM s.t").await.len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_sources_that_reference_each_other_are_both_brought_up_to_date() {
    let l = lake();
    l.source().await;
    let file = l.file("u.csv", "k,t\n1,1\n2,9\n");
    l.write("agent:a", "a second source, each referencing the other", &format!(
        "CREATE SCHEMA c;
         INSERT INTO c._gloss.schema_comment VALUES ('{{\"source\": {{\"location\": \"here\", \"delivery\": \"full\"}}}}'); CREATE SCHEMA c._build; CREATE SCHEMA c._checks;
         CREATE VIEW c._build.u AS FROM read_csv('{file}');
         COMMENT ON VIEW c._build.u IS '{{\"table\": [\"c\", \"u\"], \"key\": [\"k\"]}}';
         INSERT INTO c._gloss.load VALUES ('first')")).await.unwrap();
    l.write(
        "agent:a",
        "each references the other",
        "COMMENT ON COLUMN c.u.t IS '{\"references\": {\"table\": \"s.t\", \"column\": \"k\"}}';
         COMMENT ON COLUMN s.t.k IS '{\"references\": {\"table\": \"c.u\", \"column\": \"k\"}}'",
    )
    .await
    .unwrap();
    // each has its row view, which watches the reference into the other
    let watched = l
        .rows("SELECT schema_name FROM gloss.object WHERE live AND part = '_checks' AND object_name IN ('t_checked', 'u_checked')")
        .await;
    assert_eq!(watched.len(), 2);
    // a later load is still read
    l.file("u.csv", "k,t\n1,1\n2,9\n3,3\n");
    l.write(
        "person:p",
        "a delivery",
        "INSERT INTO c._gloss.load VALUES ('second')",
    )
    .await
    .unwrap();
    assert_eq!(l.rows("FROM c.u").await.len(), 3);
    assert_eq!(
        l.rows("FROM c._checks.u_checked WHERE len(breaks) > 0")
            .await
            .len(),
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_read_a_load_names_runs_for_a_table_whose_name_holds_a_dot() {
    let l = lake();
    let file = l.file("t.csv", "k,n\n1,a\n2,b\n");
    l.write("agent:a", "a source is set up", &format!(
        "CREATE SCHEMA s;
         INSERT INTO s._gloss.schema_comment VALUES ('{{\"source\": {{\"location\": \"here\", \"delivery\": \"full\"}}, \"owner\": \"p\"}}'); CREATE SCHEMA s._build; CREATE SCHEMA s._checks;
         CREATE VIEW s._build.t AS FROM read_csv('{file}');
         COMMENT ON VIEW s._build.t IS '{{\"table\": [\"s\", \"t.x\"], \"key\": [\"k\"]}}';
         INSERT INTO s._gloss.load VALUES ('first')")).await.unwrap();
    let answer = l.load("k,n\n1,a\n2,b\n3,c\n").await;
    let changed = &answer.state_after_call.load_changed;
    assert_eq!(changed[0]["rows_came"], 1, "{changed:?}");
    let lines = l.rows(changed[0]["read"].as_str().unwrap()).await;
    assert!(
        lines
            .iter()
            .any(|r| r["column_name"] == "n" && r["value"] == "c"),
        "{lines:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_stated_twice_in_another_order_does_not_rewrite_the_row_view_again_and_again() {
    let l = lake();
    let file = l.file("t.csv", "k,n\n1,a\n2,b\n");
    l.write("agent:a", "a source is set up", &format!(
        "CREATE SCHEMA s;
         INSERT INTO s._gloss.schema_comment VALUES ('{{\"source\": {{\"location\": \"here\", \"delivery\": \"full\"}}, \"owner\": \"p\"}}'); CREATE SCHEMA s._build; CREATE SCHEMA s._checks;
         CREATE VIEW s._build.t AS FROM read_csv('{file}');
         COMMENT ON VIEW s._build.t IS '{{\"table\": [\"s\", \"t\"], \"key\": [\"k\", \"n\"]}}';
         INSERT INTO s._gloss.load VALUES ('first')")).await.unwrap();
    l.write(
        "agent:a",
        "the key again, on the table",
        "COMMENT ON TABLE s.t IS '{\"key\": [\"n\", \"k\"]}'",
    )
    .await
    .unwrap();
    let versions = "SELECT count(*) AS n FROM __ducklake_metadata_lake.ducklake_view WHERE view_name = 't_checked'";
    let before = l.rows(versions).await[0]["n"].clone();
    for i in 0..6 {
        l.write(
            "agent:a",
            "something else",
            &format!("CREATE TABLE s.other{i} (x INT)"),
        )
        .await
        .unwrap();
    }
    assert_eq!(l.rows(versions).await[0]["n"], before);
}
