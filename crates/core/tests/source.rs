//! A source: its files land in tables, on a load and when its build view changes.

mod common;
use common::lake;

#[tokio::test(flavor = "multi_thread")]
async fn a_load_fills_the_table_and_a_full_delivery_updates_inserts_and_deletes_by_the_key() {
    let l = lake();
    l.source().await;
    let rows = l.rows("SELECT k, n, v FROM s.t ORDER BY k").await;
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["n"], "a");
    assert!(rows[1]["v"].is_null());
    l.load("k,n,v\n1,a,0.2\n2,b,0.05\n4,d,0.3\n").await;
    let rows = l.rows("SELECT k, v FROM s.t ORDER BY k").await;
    let keys: Vec<i64> = rows.iter().map(|r| r["k"].as_i64().unwrap()).collect();
    assert_eq!(keys, [1, 2, 4]);
    assert_eq!(rows[1]["v"], 0.05);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_that_is_appended_keeps_the_rows_it_had() {
    let l = lake();
    l.source_of("r", "t", "append", &[], "k,v\n1,10\n").await;
    l.deliver("r", "t", "k,v\n2,20\n").await;
    assert_eq!(l.rows("SELECT count(*) AS n FROM r.t").await[0]["n"], 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_patch_changes_and_adds_rows_and_keeps_the_rows_its_file_does_not_hold() {
    let l = lake();
    l.source_of("r", "t", "patch", &["k"], "k,v\n1,10\n2,20\n")
        .await;
    l.deliver("r", "t", "k,v\n2,25\n3,30\n").await;
    let rows = l.rows("SELECT k, v FROM r.t ORDER BY k").await;
    let values: Vec<i64> = rows.iter().map(|r| r["v"].as_i64().unwrap()).collect();
    assert_eq!(values, [10, 25, 30]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_delivery_that_repeats_its_key_is_not_loaded_and_only_its_sources_calls_are_told() {
    let l = lake();
    let answer = l
        .source_of("r", "u", "full", &["k"], "k,v\n7,1\n7,2\n")
        .await;
    assert_eq!(answer.failed_after_call.len(), 1);
    assert_eq!(answer.failed_after_call[0]["name"], "r._build.u");
    // the error names the read that lists the keys, and that read runs as it stands
    let error = answer.failed_after_call[0]["error"].as_str().unwrap();
    let read = &error[error.find("FROM gloss.key_repeats").unwrap()..];
    let repeats = l.rows(read.lines().next().unwrap()).await;
    assert_eq!(repeats.len(), 1);
    assert_eq!(repeats[0]["rows"], 2);
    assert!(
        l.rows("SELECT 1 AS x FROM gloss.objects WHERE schema_name = 'r' AND part = '' AND object_name = 'u'")
            .await
            .is_empty()
    );
    // a call about another source: the server does not work on `r`, and the answer does not name it
    let other = l.source().await;
    assert!(other.failed_after_call.is_empty());
    // the failure still stands and is read by the source's name
    let stands = l
        .rows("SELECT kind FROM gloss.results('r') WHERE error IS NOT NULL")
        .await;
    assert_eq!(stands.len(), 1);
    // a call that asks for the load again is told again
    let again = l.deliver("r", "u", "k,v\n7,1\n7,2\n").await;
    assert_eq!(again.failed_after_call.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_later_delivery_that_repeats_its_key_stops_the_load_and_leaves_the_table() {
    let l = lake();
    l.source().await;
    let answer = l.load("k,n,v\n1,a,0.2\n7,x,1\n7,y,2\n").await;
    assert_eq!(answer.failed_after_call.len(), 1);
    assert_eq!(answer.failed_after_call[0]["name"], "s._build.t");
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
    // the server wrote nothing after it: the call's snapshot is the lake's newest
    let newest = l
        .rows("SELECT max(snapshot_id) AS n FROM lake.snapshots()")
        .await;
    assert_eq!(newest[0]["n"], answer.snapshot_id.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_load_answers_with_its_tables_rows_and_which_came_went_and_changed_in_which_columns() {
    let l = lake();
    l.source().await;
    let answer = l.load("k,n,v\n1,a,0.2\n2,b,0.05\n4,d,0.3\n").await;
    let tables = &answer.state_after_call.tables;
    assert_eq!(tables.len(), 1, "{tables:?}");
    assert_eq!(tables[0]["rows"], 3);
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
async fn a_key_that_repeats_in_an_appended_source_is_a_broken_filter_in_the_answer() {
    let l = lake();
    l.source_of("r", "t", "append", &["k"], "k,v\n1,10\n").await;
    // the same file once more
    let again = l.deliver("r", "t", "k,v\n1,10\n").await;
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
    l.source_of("s", "l", "full", &["a", "b"], "a,b\n1,10\n2,20\n")
        .await;
    l.deliver("s", "l", "a,b\n1,10\n3,30\n").await;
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
        .rows("SELECT k, breaks::VARCHAR AS b FROM s._rows.t ORDER BY k")
        .await;
    assert_eq!(rows[0]["b"], "['q: maximum']");
    assert_eq!(rows[1]["b"], "['d: allowed_values', 'q: minimum']");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_marks_its_rows_and_leaves_them_out_only_where_that_was_stated() {
    let l = lake();
    let said = l.write("agent:a", "a table, two filters and a key", "CREATE SCHEMA s; CREATE SCHEMA s._checks;
         CREATE TABLE s.t AS SELECT * FROM (VALUES (1, 5, 'a'), (1, 0, 'b'), (2, 9, NULL)) x(k, q, c);
         COMMENT ON TABLE s.t IS '{\"key\": [\"k\"]}';
         COMMENT ON COLUMN s.t.q IS '{\"minimum\": 1, \"maximum\": 8, \"leave_out\": [\"minimum\"]}';
         COMMENT ON COLUMN s.t.c IS '{\"required\": true}'").await.unwrap();
    let read = "SELECT q, breaks::VARCHAR AS b, left_out::VARCHAR AS o FROM s._rows.t ORDER BY q";
    let rows = l.rows(read).await;
    let got = |rows: &[glossdb_engine::Row], i: usize| {
        format!(
            "{} {}",
            rows[i]["b"].as_str().unwrap(),
            rows[i]["o"].as_str().unwrap()
        )
    };
    assert_eq!(
        got(&rows, 0),
        "['q: minimum', 'key: repeats'] ['q: minimum']"
    );
    assert_eq!(got(&rows, 1), "['key: repeats'] []");
    assert_eq!(got(&rows, 2), "['c: required', 'q: maximum'] []");
    // the answer says of each broken filter whether it leaves its rows out
    let out: Vec<String> = said
        .state_after_call
        .filters_broken
        .iter()
        .map(|r| {
            format!(
                "{} {} {}",
                r["filter"].as_str().unwrap(),
                r["rows"],
                r["leaves_out"]
            )
        })
        .collect();
    assert_eq!(
        out,
        [
            "c: required 1 false",
            "key: repeats 2 false",
            "q: maximum 1 false",
            "q: minimum 1 true"
        ]
    );
    // stated on the table for its key, withdrawn on the column
    l.write(
        "agent:a",
        "the key leaves out, the minimum no longer",
        "COMMENT ON TABLE s.t IS '{\"key\": [\"k\"], \"leave_out\": [\"key\"]}';
         COMMENT ON COLUMN s.t.q IS '{\"minimum\": 1, \"maximum\": 8}'",
    )
    .await
    .unwrap();
    let rows = l.rows(read).await;
    assert_eq!(
        got(&rows, 0),
        "['q: minimum', 'key: repeats'] ['key: repeats']"
    );
    assert_eq!(got(&rows, 2), "['c: required', 'q: maximum'] []");
    assert_eq!(
        l.rows("FROM s._rows.t WHERE len(left_out) = 0").await.len(),
        1
    );
    // a rule named that is not stated there shows as a fact not understood
    let said = l
        .write(
            "agent:a",
            "a name that is no rule here",
            "COMMENT ON COLUMN s.t.c IS '{\"required\": true, \"leave_out\": [\"required\", \"pattern\"]}'",
        )
        .await
        .unwrap();
    let state = &said.state_after_call;
    assert_eq!(state.facts_not_understood.len(), 1, "{state:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delivered_value_that_does_not_fit_the_columns_type_stops_the_load_and_leaves_the_table()
{
    let l = lake();
    l.source_of("s", "n", "full", &["k"], "k,v\n1,1\n2,2\n")
        .await;
    // whole numbers again, and a value the column holds as it is: both load
    let said = l.deliver("s", "n", "k,v\n1,1\n2,5\n").await;
    assert_eq!(said.failed_after_call.len(), 0);
    let said = l.deliver("s", "n", "k,v\n1,1.5\n2,2.4\n").await;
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
async fn a_key_takes_a_new_column_once_the_table_has_it_and_a_refusal_ends_with_its_cause() {
    let l = lake();
    l.source().await;
    let key = async |key: &str| {
        let stated = format!(
            "COMMENT ON VIEW s._build.t IS '{{\"table\": [\"s\", \"t\"], \"key\": {key}}}'"
        );
        l.write("agent:a", "a key", &stated).await.unwrap()
    };
    let delivery = "k,n,v,w\n1,a,0.2,x\n2,b,,y\n3,c,0.1,x\n";
    // the table does not have the column: the load stops, and so does the row view that watches the key
    key("[\"k\", \"w\"]").await;
    assert_eq!(l.load(delivery).await.failed_after_call.len(), 2);
    assert_eq!(l.rows("FROM s.t").await.len(), 3);
    // the key as it was: the row view stands with that text already, and nothing is reported any more
    assert!(
        key("[\"k\"]")
            .await
            .failed_after_call
            .iter()
            .all(|f| f["kind"] == "build")
    );
    assert!(l.load(delivery).await.failed_after_call.is_empty());
    let stands = "FROM gloss.results('s') WHERE error IS NOT NULL OR kind = 'filters'";
    assert!(l.rows(stands).await.is_empty());
    // the table has the column now, filled in each row
    key("[\"k\", \"w\"]").await;
    assert!(l.load(delivery).await.failed_after_call.is_empty());
    assert_eq!(l.rows("FROM s.t WHERE w IS NOT NULL").await.len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_engine_refuses_after_a_call_is_one_snapshot_and_the_rest_is_done() {
    let l = lake();
    let mut made = "CREATE SCHEMA s; CREATE SCHEMA s._build; INSERT INTO s._gloss.schema_comment
         VALUES ('{\"source\": {\"delivery\": \"full\"}}'); INSERT INTO s._gloss.load VALUES ('first');"
        .to_string();
    // b and d repeat their key
    for (table, second) in [("a", 2), ("b", 1), ("c", 2), ("d", 1), ("e", 2)] {
        let file = l.file(&format!("{table}.csv"), &format!("k\n1\n{second}\n"));
        made += &format!(
            "CREATE VIEW s._build.{table} AS FROM read_csv('{file}');
             COMMENT ON VIEW s._build.{table} IS '{{\"table\": [\"s\", \"{table}\"], \"key\": [\"k\"]}}';"
        );
    }
    let said = l.write("agent:a", "five tables", &made).await.unwrap();
    let failed: Vec<_> = said.failed_after_call.iter().map(|f| &f["name"]).collect();
    assert_eq!(failed, ["s._build.b", "s._build.d"]);
    let filled =
        "SELECT object_name FROM gloss.objects WHERE schema_name = 's' AND part = '' ORDER BY ALL";
    let filled = l.rows(filled).await;
    let filled: Vec<_> = filled.iter().map(|r| &r["object_name"]).collect();
    assert_eq!(filled, ["a", "c", "e"]);
    let refusals =
        "SELECT DISTINCT snapshot_id FROM gloss._lib.rows('s', 'result') WHERE error IS NOT NULL";
    assert_eq!(l.rows(refusals).await.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_sources_that_reference_each_other_each_have_their_row_view_and_still_load() {
    let l = lake();
    l.source().await;
    l.source_of("c", "u", "full", &["k"], "k,t\n1,1\n2,9\n")
        .await;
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
        .rows("SELECT schema_name FROM gloss.objects WHERE part = '_rows' AND object_name IN ('t', 'u')")
        .await;
    assert_eq!(watched.len(), 2);
    // a later load is still read
    l.deliver("c", "u", "k,t\n1,1\n2,9\n3,3\n").await;
    assert_eq!(l.rows("FROM c.u").await.len(), 3);
    assert_eq!(
        l.rows("FROM c._rows.u WHERE len(breaks) > 0").await.len(),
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
async fn a_key_stated_again_in_another_order_is_the_same_key_and_the_row_view_is_not_rewritten() {
    let l = lake();
    l.source_of("s", "t", "full", &["k", "n"], "k,n\n1,a\n2,b\n")
        .await;
    l.write(
        "agent:a",
        "the key again, on the table",
        "COMMENT ON TABLE s.t IS '{\"key\": [\"n\", \"k\"]}'",
    )
    .await
    .unwrap();
    let versions = "SELECT count(*) AS n FROM __ducklake_metadata_lake.ducklake_view v JOIN __ducklake_metadata_lake.ducklake_schema p USING (schema_id) WHERE v.view_name = 't' AND p.schema_name = '_rows'";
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

#[tokio::test(flavor = "multi_thread")]
async fn something_stated_on_a_build_view_reads_no_file() {
    let l = lake();
    l.source().await;
    // the file changes and nobody asks for a load
    l.file("t.csv", "k,n,v\n1,a,0.2\n9,z,0.9\n");
    for stated in [
        "COMMENT ON VIEW s._build.t IS '{\"table\": [\"s\", \"t\"], \"key\": [\"k\"], \"description\": \"d\"}'",
        "COMMENT ON COLUMN s._build.t.n IS '{\"description\": \"d\"}'",
    ] {
        let said = l.write("agent:a", "stated", stated).await.unwrap();
        assert!(
            said.state_after_call.load_changed.is_empty(),
            "{:?}",
            said.state_after_call
        );
        assert_eq!(l.rows("FROM s.t").await.len(), 3);
    }
    // the view written anew is a new way to read the file: the table is read through it
    l.write(
        "agent:a",
        "one column fewer",
        &format!(
            "CREATE OR REPLACE VIEW s._build.t AS SELECT k, n FROM read_csv('{}')",
            l.file("t.csv", "k,n,v\n1,a,0.2\n9,z,0.9\n")
        ),
    )
    .await
    .unwrap();
    assert_eq!(l.rows("FROM s.t").await.len(), 2);
    // a contract's table the same: what is stated on its view builds nothing anew
    l.write(
        "agent:a",
        "a table of a contract",
        "CREATE SCHEMA c; CREATE SCHEMA c._build; CREATE VIEW c._build.b AS SELECT k, n FROM s.t;
         COMMENT ON VIEW c._build.b IS '{\"table\": [\"c\", \"x\"], \"key\": [\"k\"]}'",
    )
    .await
    .unwrap();
    assert_eq!(l.rows("FROM c.x").await.len(), 2);
    let by_server = "SELECT count(*) AS n FROM lake.snapshots() WHERE author = 'server'";
    let before = l.rows(by_server).await[0]["n"].clone();
    l.write(
        "agent:a",
        "words",
        "COMMENT ON VIEW c._build.b IS '{\"table\": [\"c\", \"x\"], \"key\": [\"k\"], \"description\": \"d\"}'",
    )
    .await
    .unwrap();
    assert_eq!(l.rows(by_server).await[0]["n"], before);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_servers_work_follows_what_was_committed_and_only_in_a_source_or_contract() {
    let l = lake();
    l.source().await;
    // a table outside every source and contract is the caller's alone: nothing to do, nothing failed
    let made = l
        .write(
            "agent:a",
            "a table of my own",
            "CREATE TABLE mine AS SELECT 1 AS a",
        )
        .await
        .unwrap();
    assert!(
        made.failed_after_call.is_empty(),
        "{:?}",
        made.failed_after_call
    );
    // a call that committed a build view itself and then stopped: the view is there, so its table is too
    let stopped = l
        .write(
            "agent:a",
            "commits, then stops",
            "CREATE SCHEMA c; CREATE SCHEMA c._build; CREATE VIEW c._build.b AS SELECT k, n FROM s.t;
             COMMENT ON VIEW c._build.b IS '{\"table\": [\"c\", \"x\"], \"key\": [\"k\"]}'; COMMIT; SELECT * FROM nothing_here",
        )
        .await;
    assert!(stopped.is_err());
    assert_eq!(l.rows("FROM c.x").await.len(), 3);
    // a view that names what it reads with the catalog enters, with its columns and what it reads
    l.write(
        "agent:a",
        "named in full",
        "CREATE VIEW c.o AS SELECT * FROM lake.s._build.t",
    )
    .await
    .unwrap();
    let columns = l
        .rows("SELECT column_name FROM gloss.columns WHERE schema_name = 'c' AND part = '' AND object_name = 'o'")
        .await;
    assert_eq!(columns.len(), 3);
    let reads = l
        .rows("SELECT part, object_name FROM gloss.upstream('c', 'o')")
        .await;
    assert!(
        reads
            .iter()
            .any(|r| r["part"] == "_build" && r["object_name"] == "t"),
        "{reads:?}"
    );
    // a table's key is the one stated on the view that fills it: leaving its repeats out names a stated rule
    let said = l
        .write(
            "agent:a",
            "repeats leave",
            "COMMENT ON TABLE s.t IS '{\"leave_out\": [\"key\"]}'",
        )
        .await
        .unwrap();
    assert!(
        said.state_after_call.facts_not_understood.is_empty(),
        "{:?}",
        said.state_after_call.facts_not_understood
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_lines_a_load_leaves_out_are_counted_in_the_answer_and_read_afterwards_as_they_stood_in_the_file()
 {
    let l = lake();
    let file = l.file("t.csv", "k,n,v\n1,a,0.2\nx,b,0.1\n3,c,zz\n4,d,0.4\n");
    let answer = l.write("agent:a", "a source whose reader keeps what it rejects", &format!(
        "CREATE SCHEMA s; CREATE SCHEMA s._build;
         INSERT INTO s._gloss.schema_comment VALUES ('{{\"source\": {{\"location\": \"here\", \"delivery\": \"full\"}}, \"owner\": \"p\"}}');
         CREATE VIEW s._build.t AS FROM read_csv('{file}', columns = {{'k': 'INTEGER', 'n': 'VARCHAR', 'v': 'DOUBLE'}}, store_rejects = true);
         COMMENT ON VIEW s._build.t IS '{{\"table\": [\"s\", \"t\"], \"key\": [\"k\"]}}';
         INSERT INTO s._gloss.load VALUES ('first')")).await.unwrap();
    assert!(answer.failed_after_call.is_empty(), "{answer:?}");
    let changed = &answer.state_after_call.load_changed;
    assert_eq!(changed[0]["rows_came"], 2, "{changed:?}");
    assert_eq!(changed[0]["rows_rejected"], 2);
    let read = "SELECT object_name, line, column_name, csv_line FROM gloss.rejected('s')";
    let lines = l.rows(read).await;
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["object_name"], "t");
    assert_eq!(lines[0]["line"], 3);
    assert_eq!(lines[0]["column_name"], "k");
    assert_eq!(lines[1]["csv_line"], "3,c,zz");
    // the next delivery has one such line: the read gives the newest load's, the table keeps both loads'
    let next = l.load("k,n,v\n1,a,0.2\n3,c,0.3\n4,d,0.4\n5,e,-\n").await;
    assert_eq!(next.state_after_call.load_changed[0]["rows_rejected"], 1);
    let lines = l.rows(read).await;
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["csv_line"], "5,e,-");
    assert_eq!(
        l.rows("SELECT count(*) AS n FROM s._gloss.rejected").await[0]["n"],
        3
    );
    // a delivery that fits leaves none, and the answer does not name them
    let clean = l.load("k,n,v\n1,a,0.2\n3,c,0.3\n4,d,0.4\n").await;
    assert!(
        clean.state_after_call.load_changed[0]
            .get("rows_rejected")
            .is_none()
    );
    assert!(l.rows(read).await.is_empty());
    // a build view written anew loads without being asked to: the answer names what it left out as well
    let file = l.file("u.csv", "k,n,v\n1,a,0.2\n3,c,-\n");
    let anew = l.write("agent:a", "another file", &format!(
        "CREATE OR REPLACE VIEW s._build.t AS FROM read_csv('{file}', columns = {{'k': 'INTEGER', 'n': 'VARCHAR', 'v': 'DOUBLE'}}, store_rejects = true)")).await.unwrap();
    let changed = &anew.state_after_call.load_changed[0];
    assert_eq!(
        (&changed["rows_went"], &changed["rows_rejected"]),
        (&2.into(), &1.into())
    );
    // another source, read without the option, on the same connections: its load stores no line of this one
    l.source_of("r", "u", "full", &["k"], "k,v\n7,1\n").await;
    assert!(
        l.rows("SELECT 1 AS x FROM r._gloss.rejected")
            .await
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_load_with_nothing_to_read_and_an_unknown_fact_on_a_schema_are_answered() {
    let l = lake();
    let said = l
        .write(
            "agent:a",
            "a load of what has no build view",
            "CREATE SCHEMA s; INSERT INTO s._gloss.schema_comment VALUES ('{\"ownr\": \"p\"}');
             INSERT INTO s._gloss.load VALUES ('first')",
        )
        .await
        .unwrap();
    assert_eq!(said.failed_after_call.len(), 1, "{said:?}");
    assert_eq!(said.failed_after_call[0]["kind"], "load");
    assert_eq!(said.failed_after_call[0]["name"], "s");
    assert_eq!(said.state_after_call.facts_not_understood.len(), 1);
    assert_eq!(said.state_after_call.facts_not_understood[0]["on"], "s");
    // a view fills a table now, and nobody said yet that the schema is a source: its load is answered
    let file = l.file("t.csv", "k,v\n1,0.2\n");
    let said = l
        .write(
            "agent:a",
            "a build view",
            &format!(
                "CREATE SCHEMA s._build; CREATE VIEW s._build.t AS FROM read_csv('{file}');
                 COMMENT ON VIEW s._build.t IS '{{\"table\": [\"s\", \"t\"], \"key\": [\"k\"]}}';
                 INSERT INTO s._gloss.load VALUES ('first')"
            ),
        )
        .await
        .unwrap();
    assert!(said.failed_after_call.is_empty(), "{said:?}");
    assert_eq!(said.state_after_call.load_changed[0]["rows_came"], 1);
    // the same on a schema that stands, and then corrected
    for (comment, problems) in [("{\"purpos\": \"p\"}", 1), ("{\"owner\": \"p\"}", 0)] {
        let stated = format!("INSERT INTO s._gloss.schema_comment VALUES ('{comment}')");
        let said = l.write("agent:a", "stated", &stated).await.unwrap();
        let found = &said.state_after_call.facts_not_understood;
        assert_eq!(found.len(), problems, "{said:?}");
        assert!(said.failed_after_call.is_empty());
    }
}
