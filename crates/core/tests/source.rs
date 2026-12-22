//! A source: its files land in tables, on a load and when its build view changes.

mod common;
use common::lake;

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
async fn a_delivery_that_changes_no_row_answers_that_nothing_came() {
    let l = lake();
    l.source().await;
    let answer = l.load("k,n,v\n1,a,0.2\n2,b,\n3,c,0.1\n").await;
    let changed = &answer.state_after_call.load_changed;
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert_eq!(changed[0]["rows_added"], 0);
    assert!(changed[0].get("query").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_row_with_an_empty_key_is_matched_and_not_added_again() {
    let l = lake();
    l.source_of("s", "t", "patch", &["k"], "k,n,v\n1,a,0.2\n")
        .await;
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
    let broken = &again.state_after_call.rules_violated;
    assert!(
        broken
            .iter()
            .any(|r| r["table"] == "r.t" && r["rule"] == "key: repeats" && r["rows"] == 2),
        "{:?}",
        again.state_after_call
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_table_of_its_key_alone_takes_a_patch() {
    let l = lake();
    l.source_of("s", "l", "patch", &["a", "b"], "a,b\n1,10\n2,20\n")
        .await;
    l.deliver("s", "l", "a,b\n1,10\n3,30\n").await;
    let rows = l.rows("SELECT a FROM s.l ORDER BY a").await;
    assert_eq!(
        rows.iter()
            .map(|r| r["a"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        [1, 2, 3]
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
    assert_eq!(said.state_after_call.metadata_invalid.len(), 1);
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
        .rows("SELECT k, violations::VARCHAR AS b FROM s._rows.t ORDER BY k")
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
    let read =
        "SELECT q, violations::VARCHAR AS b, left_out::VARCHAR AS o FROM s._rows.t ORDER BY q";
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
        .rules_violated
        .iter()
        .map(|r| {
            format!(
                "{} {} {}",
                r["rule"].as_str().unwrap(),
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
    assert_eq!(state.metadata_invalid.len(), 1, "{state:?}");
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
async fn a_failed_load_is_no_longer_reported_once_its_build_view_is_dropped() {
    let l = lake();
    l.source_of("s", "n", "full", &["k"], "k,v\n1,1\n2,2\n")
        .await;
    let failed = l.deliver("s", "n", "k,v\n1,1.5\n2,2.4\n").await;
    assert_eq!(failed.failed_after_call.len(), 1);
    // a later write to the source still reports the load that failed
    let later = l
        .write("agent:a", "a view", "CREATE VIEW s.w AS SELECT 1 AS one")
        .await
        .unwrap();
    assert_eq!(later.failed_after_call.len(), 1);
    let dropped = l
        .write("agent:a", "the build view goes", "DROP VIEW s._build.n")
        .await
        .unwrap();
    assert!(dropped.failed_after_call.is_empty(), "{dropped:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_the_table_no_longer_has_stops_a_patch_and_leaves_the_table() {
    let l = lake();
    l.source_of("s", "t", "patch", &["k"], "k,n,v\n1,a,0.2\n2,b,\n3,c,0.1\n")
        .await;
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
    l.source_of("s", "t", "patch", &["k"], "k,n,v\n1,a,0.2\n2,b,\n3,c,0.1\n")
        .await;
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
async fn two_sources_that_reference_each_other_each_have_their_row_view_and_still_load() {
    let l = lake();
    l.source().await;
    l.source_of("c", "u", "full", &["k"], "k,t\n1,1\n2,9\n")
        .await;
    l.write(
        "agent:a",
        "each references the other",
        "COMMENT ON COLUMN c.u.t IS '{\"references\": {\"table\": [\"s\", \"t\"], \"column\": \"k\"}}';
         COMMENT ON COLUMN s.t.k IS '{\"references\": {\"table\": [\"c\", \"u\"], \"column\": \"k\"}}'",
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
        l.rows("FROM c._rows.u WHERE len(violations) > 0")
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
    assert_eq!(changed[0]["rows_added"], 1, "{changed:?}");
    let lines = l.rows(changed[0]["query"].as_str().unwrap()).await;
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
        "the columns by name",
        &format!(
            "CREATE OR REPLACE VIEW s._build.t AS SELECT k, n, v FROM read_csv('{}')",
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
        said.state_after_call.metadata_invalid.is_empty(),
        "{:?}",
        said.state_after_call.metadata_invalid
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
    assert_eq!(changed[0]["rows_added"], 2, "{changed:?}");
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
        (&changed["rows_removed"], &changed["rows_rejected"]),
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
    assert_eq!(said.state_after_call.metadata_invalid.len(), 1);
    assert_eq!(said.state_after_call.metadata_invalid[0]["object"], "s");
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
    assert_eq!(said.state_after_call.load_changed[0]["rows_added"], 1);
    // the same on a schema that stands, and then corrected
    for (comment, problems) in [("{\"purpos\": \"p\"}", 1), ("{\"owner\": \"p\"}", 0)] {
        let stated = format!("INSERT INTO s._gloss.schema_comment VALUES ('{comment}')");
        let said = l.write("agent:a", "stated", &stated).await.unwrap();
        let found = &said.state_after_call.metadata_invalid;
        assert_eq!(found.len(), problems, "{said:?}");
        assert!(said.failed_after_call.is_empty());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_delivery_is_the_table_row_for_row_and_reads_no_key() {
    let l = lake();
    // no key is stated, and a row is there twice
    l.source_of("r", "t", "full", &[], "k,v\n1,10\n1,10\n2,20\n")
        .await;
    let answer = l.deliver("r", "t", "k,v\n1,10\n2,21\n3,30\n3,30\n").await;
    assert!(answer.failed_after_call.is_empty(), "{answer:?}");
    let rows = l.rows("SELECT k, v FROM r.t ORDER BY ALL").await;
    let held: Vec<(i64, i64)> = rows
        .iter()
        .map(|r| (r["k"].as_i64().unwrap(), r["v"].as_i64().unwrap()))
        .collect();
    assert_eq!(held, [(1, 10), (2, 21), (3, 30), (3, 30)]);
    // a row that differs went and came; the read the answer names sets what came against what stood
    let changed = &answer.state_after_call.load_changed;
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert_eq!(changed[0]["table"], "r.t");
    assert_eq!(changed[0]["rows_added"], 3);
    assert_eq!(changed[0]["rows_removed"], 2);
    let lines = l.rows(changed[0]["query"].as_str().unwrap()).await;
    assert!(
        lines.iter().any(|r| r["column_name"] == "k"
            && r["line"] == "share of a value"
            && r["value"] == "3"),
        "{lines:?}"
    );
    // a key stated on the table afterwards is a rule: the row that repeats it is marked, and the next delivery is taken
    let stated = l
        .write(
            "agent:a",
            "what a row is known by",
            "COMMENT ON TABLE r.t IS '{\"key\": [\"k\"]}'",
        )
        .await
        .unwrap();
    let repeats = |answer: &glossdb_core::Answer| {
        answer
            .state_after_call
            .rules_violated
            .iter()
            .find(|r| r["table"] == "r.t" && r["rule"] == "key: repeats")
            .map(|r| r["rows"].clone())
    };
    assert_eq!(repeats(&stated), Some(2.into()), "{stated:?}");
    let next = l.deliver("r", "t", "k,v\n1,10\n3,30\n4,40\n4,41\n").await;
    assert!(next.failed_after_call.is_empty(), "{next:?}");
    assert_eq!(repeats(&next), Some(2.into()), "{next:?}");
    assert_eq!(l.rows("FROM r.t").await.len(), 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_delivery_reports_a_row_whose_stated_key_stays_as_changed() {
    let l = lake();
    l.source_of("r", "t", "full", &[], "k,v\n1,10\n2,20\n3,30\n3,31\n")
        .await;
    l.write(
        "agent:a",
        "what a row is known by",
        "COMMENT ON TABLE r.t IS '{\"key\": [\"k\"]}'",
    )
    .await
    .unwrap();
    // key 1 has another value, key 2 is gone, key 4 is new; two rows with key 3 go and two come, so none is paired
    let answer = l.deliver("r", "t", "k,v\n1,11\n3,32\n3,33\n4,40\n").await;
    assert!(answer.failed_after_call.is_empty(), "{answer:?}");
    let changed = &answer.state_after_call.load_changed;
    assert_eq!(changed[0]["rows_changed"], 1, "{changed:?}");
    assert_eq!(changed[0]["columns_changed"]["v"], 1);
    assert_eq!(changed[0]["rows_added"], 3);
    assert_eq!(changed[0]["rows_removed"], 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_patch_is_merged_by_the_key_of_its_table_and_one_that_repeats_it_or_has_none_is_not_applied()
 {
    let l = lake();
    l.source_of("r", "t", "patch", &[], "k,v\n1,10\n2,20\n")
        .await;
    // no key yet: the patch cannot say which row it changes
    let none = l.deliver("r", "t", "k,v\n2,25\n3,30\n").await;
    assert_eq!(none.failed_after_call.len(), 1, "{none:?}");
    assert_eq!(none.failed_after_call[0]["name"], "r._build.t");
    // the key stated on the table, where a rule is stated: the next load reads it there
    l.write(
        "agent:a",
        "what a row is known by",
        "COMMENT ON TABLE r.t IS '{\"key\": [\"k\"]}'",
    )
    .await
    .unwrap();
    let merged = l.deliver("r", "t", "k,v\n2,25\n3,30\n").await;
    assert!(merged.failed_after_call.is_empty(), "{merged:?}");
    let changed = &merged.state_after_call.load_changed;
    assert_eq!(changed[0]["rows_added"], 1);
    assert_eq!(changed[0]["rows_removed"], 0);
    assert_eq!(changed[0]["rows_changed"], 1);
    assert_eq!(changed[0]["columns_changed"]["v"], 1);
    let values = "SELECT list(v ORDER BY k) AS v FROM r.t";
    assert_eq!(
        l.rows(values).await[0]["v"],
        serde_json::json!([10, 25, 30])
    );
    // a patch that repeats the key: not applied, the table stands, and the error names the read of the keys
    let twice = l.deliver("r", "t", "k,v\n7,1\n7,2\n").await;
    assert_eq!(twice.failed_after_call.len(), 1, "{twice:?}");
    let error = twice.failed_after_call[0]["error"].as_str().unwrap();
    let read = &error[error.find("FROM gloss.key_repeats").unwrap()..];
    let repeats = l.rows(read.lines().next().unwrap()).await;
    assert_eq!(repeats.len(), 1);
    assert_eq!(repeats[0]["rows"], 2);
    assert_eq!(
        l.rows(values).await[0]["v"],
        serde_json::json!([10, 25, 30])
    );
    // a call about another source is not told; the outcome stands, and a call that asks for the load again is told again
    assert!(l.source().await.failed_after_call.is_empty());
    let stands = "SELECT kind FROM gloss.results('r') WHERE error IS NOT NULL";
    assert_eq!(l.rows(stands).await.len(), 1);
    let again = l.deliver("r", "t", "k,v\n7,1\n7,2\n").await;
    assert_eq!(again.failed_after_call.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn where_one_table_of_a_delivery_is_stopped_none_of_that_source_moves_and_another_source_does()
 {
    let l = lake();
    l.source_of("r", "t", "full", &[], "k\n1\n").await;
    let mut made = "CREATE SCHEMA s; CREATE SCHEMA s._build; INSERT INTO s._gloss.schema_comment
         VALUES ('{\"source\": {\"delivery\": \"full\"}}'); INSERT INTO s._gloss.load VALUES ('first');"
        .to_string();
    for table in ["a", "b", "c"] {
        let file = l.file(&format!("{table}.csv"), "k,v\n1,1\n2,2\n");
        made += &format!(
            "CREATE VIEW s._build.{table} AS FROM read_csv('{file}');
             COMMENT ON VIEW s._build.{table} IS '{{\"table\": [\"s\", \"{table}\"]}}';"
        );
    }
    l.write("agent:a", "three tables", &made).await.unwrap();
    // the next delivery of both sources in one call: every file has a new row, and `b` a value its column does not hold
    for table in ["a", "c"] {
        l.file(&format!("{table}.csv"), "k,v\n1,1\n2,2\n3,3\n");
    }
    l.file("b.csv", "k,v\n1,1\n2,2\n3,3.5\n");
    l.file("t.csv", "k\n1\n2\n");
    let asked =
        "INSERT INTO s._gloss.load VALUES ('next'); INSERT INTO r._gloss.load VALUES ('next')";
    let said = l.write("person:p", "a delivery", asked).await.unwrap();
    // each table of that source is named: the one the engine stopped, and the two it took along, in the same words
    let failed = &said.failed_after_call;
    let names: Vec<_> = failed.iter().map(|f| &f["name"]).collect();
    assert_eq!(
        names,
        ["s._build.a", "s._build.b", "s._build.c"],
        "{failed:?}"
    );
    assert_eq!(failed[0]["error"], failed[2]["error"]);
    assert_ne!(failed[0]["error"], failed[1]["error"]);
    let rows = "SELECT (SELECT count(*) FROM s.a) AS a, (SELECT count(*) FROM s.b) AS b, (SELECT count(*) FROM s.c) AS c, (SELECT count(*) FROM r.t) AS t";
    let now = l.rows(rows).await;
    assert_eq!(
        [&now[0]["a"], &now[0]["b"], &now[0]["c"], &now[0]["t"]],
        [2, 2, 2, 2],
        "{now:?}"
    );
    // what was refused is one snapshot
    let refusals =
        "SELECT DISTINCT snapshot_id FROM gloss._lib.rows('s', 'result') WHERE error IS NOT NULL";
    assert_eq!(l.rows(refusals).await.len(), 1);
    // the contract of the source says it at each table, for whoever comes next
    let loads = "SELECT object_name, result->>'rows_delivered' AS rows, result->>'error' IS NOT NULL AS failed, result->>'problem' IS NOT NULL AS red
                 FROM gloss.contract('s') WHERE part = '' AND result IS NOT NULL ORDER BY object_name";
    let stands = l.rows(loads).await;
    assert_eq!(stands.len(), 3);
    assert!(
        stands
            .iter()
            .all(|t| t["failed"] == true && t["red"] == true),
        "{stands:?}"
    );
    // the delivery corrected: all of it is taken, and the contract says the rows of each table
    let next = l.deliver("s", "b", "k,v\n1,1\n2,2\n3,3\n").await;
    assert!(next.failed_after_call.is_empty(), "{next:?}");
    let stands = l.rows(loads).await;
    assert!(
        stands
            .iter()
            .all(|t| t["rows"] == "3" && t["failed"] == false && t["red"] == false),
        "{stands:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_load_is_compared_after_a_later_load_added_a_column() {
    let l = lake();
    l.source().await;
    // a delivery that only changes a row: the answer names the statement that compares it
    let second = l.load("k,n,v\n1,a,0.2\n2,b,0.5\n3,c,0.1\n").await;
    let changed = &second.state_after_call.load_changed[0];
    assert_eq!(changed["rows_changed"], 1, "{changed:?}");
    let compare = changed["query"].as_str().unwrap().to_string();
    let lines = l.rows(&compare).await.len();
    assert!(lines > 0);
    // a later delivery adds a column: the earlier load is compared as before
    l.load("k,n,v,w\n1,a,0.2,x\n2,b,0.5,y\n3,c,0.1,z\n").await;
    assert_eq!(l.rows(&compare).await.len(), lines);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_load_is_compared_with_the_table_before_it_whatever_is_loaded_later() {
    let l = lake();
    l.source_of("s", "t", "append", &[], "i,v\n1,1\n2,2\n")
        .await;
    let second = l.load("i,v\n3,3\n").await;
    let compare = second.state_after_call.load_changed[0]["query"]
        .as_str()
        .unwrap()
        .to_string();
    let typical = format!(
        "SELECT before FROM ({compare}) WHERE column_name = 'v' AND line = 'typical value'"
    );
    let first = l.rows(&typical).await;
    assert_eq!(first[0]["before"], "1.5");
    // the row of the table in the contract names the same comparison
    let named = l
        .rows("SELECT result->>'query' AS query FROM gloss.contract('s') WHERE (part, object_name, column_name) = ('', 't', '')")
        .await;
    let named = named[0]["query"].as_str().unwrap();
    assert_eq!(l.rows(named).await, l.rows(&compare).await);
    l.load("i,v\n4,100\n5,200\n").await;
    assert_eq!(l.rows(&typical).await, first);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_delivery_without_a_column_of_the_table_fails() {
    let l = lake();
    l.source().await;
    let answer = l.load("k,n\n1,a\n2,b\n3,c\n4,d\n").await;
    let failed = &answer.failed_after_call;
    assert_eq!(failed.len(), 1, "{answer:?}");
    assert!(
        failed[0]["error"].as_str().unwrap().contains("\"v\""),
        "{failed:?}"
    );
    let stands = l.rows("SELECT count(*) AS n, count(v) AS v FROM s.t").await;
    assert_eq!((&stands[0]["n"], &stands[0]["v"]), (&3.into(), &2.into()));
}

#[tokio::test(flavor = "multi_thread")]
async fn two_failures_do_not_split_a_delivery() {
    let l = lake();
    l.write(
        "agent:a",
        "three tables of two schemas",
        "CREATE SCHEMA a; CREATE SCHEMA b; CREATE SCHEMA a._build; CREATE SCHEMA b._build;
         CREATE TABLE a.x(i INT); INSERT INTO a.x VALUES (0);
         CREATE TABLE a.y(i INT); INSERT INTO a.y VALUES (0);
         CREATE TABLE b.z(i INT); INSERT INTO b.z VALUES (0)",
    )
    .await
    .unwrap();
    // x and z depend on nothing, y on x: the order is x, z, y. z and y cannot be converted
    let answer = l
        .write(
            "agent:a",
            "their build views",
            r#"CREATE VIEW a._build.x AS SELECT 1 AS i;
               COMMENT ON VIEW a._build.x IS '{"table": ["a", "x"]}';
               CREATE VIEW b._build.z AS SELECT 1.5 AS i;
               COMMENT ON VIEW b._build.z IS '{"table": ["b", "z"]}';
               CREATE VIEW a._build.y AS SELECT i + 0.5 AS i FROM a.x;
               COMMENT ON VIEW a._build.y IS '{"table": ["a", "y"]}'"#,
        )
        .await
        .unwrap();
    assert_eq!(answer.failed_after_call.len(), 3, "{answer:?}");
    let stands = l
        .rows("SELECT a.x.i AS x, a.y.i AS y, b.z.i AS z FROM a.x, a.y, b.z")
        .await;
    assert_eq!(stands[0]["x"], 0, "{stands:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_beside_a_load_does_not_load_the_file_again() {
    let l = lake();
    l.source_of("s", "t", "append", &[], "i\n1\n2\n").await;
    l.file("t.csv", "i\n3\n4\n");
    // the first call changes nothing and takes long; the load is sent while it runs
    let (slow, load) = tokio::join!(
        l.write(
            "agent:a",
            "nothing is written",
            "SELECT sum(sqrt(i)) FROM range(500000000) t(i)"
        ),
        async {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            l.write(
                "agent:b",
                "a load",
                "INSERT INTO s._gloss.load VALUES ('again')",
            )
            .await
        }
    );
    assert_eq!(slow.unwrap().snapshot_id, None);
    assert!(load.unwrap().failed_after_call.is_empty());
    let rows = l.rows("SELECT list(i ORDER BY i) AS i FROM s.t").await;
    assert_eq!(rows[0]["i"], serde_json::json!([1, 2, 3, 4]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_load_runs_a_check_that_reads_the_file_and_no_table() {
    let l = lake();
    l.source().await;
    let file = l.file("t.csv", "k,n,v\n1,a,0.2\n2,b,\n3,c,0.1\n");
    l.write(
        "agent:a",
        "a check on the delivered file",
        &format!("CREATE VIEW s._checks.high AS SELECT k FROM read_csv('{file}') WHERE k > 100"),
    )
    .await
    .unwrap();
    let found =
        "SELECT scope, pending, rows_found FROM gloss.checks('s') WHERE object_name = 'high'";
    let initial = l.rows(found).await;
    assert_eq!(initial[0]["scope"], "table");
    assert_eq!(initial[0]["rows_found"], 0);
    let delivery = r#"COMMENT ON VIEW s._checks.high IS '{"check":{"scope":"delivery"}}'"#;
    l.write("agent:a", "check the delivery", delivery)
        .await
        .unwrap();
    assert_eq!(l.rows(found).await[0]["pending"], true);
    let answer = l.load("k,n,v\n1,a,0.2\n2,b,\n3,c,0.1\n101,d,0.4\n").await;
    assert_eq!(l.rows(found).await[0]["rows_found"], 1, "{answer:?}");

    // Switching back to delivery scope cannot reuse the result from the previous definition.
    let table = r#"COMMENT ON VIEW s._checks.high IS '{"check":{"scope":"table"}}'"#;
    l.write("agent:a", "current snapshot", table).await.unwrap();
    assert_eq!(l.rows(found).await[0]["scope"], "table");
    l.write("agent:a", "delivery again", delivery)
        .await
        .unwrap();
    assert_eq!(l.rows(found).await[0]["pending"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_result_survives_a_file_change_a_table_update_and_a_restart() {
    let mut l = lake();
    l.source().await;
    let file = l.file("expected.csv", "k\n4\n5\n");
    let sql = format!(
        r#"
        CREATE VIEW s._checks.missing AS SELECT k FROM read_csv('{file}') ANTI JOIN s.t USING (k);
        COMMENT ON VIEW s._checks.missing IS '{{"check":{{"scope":"delivery","rule":"every expected key arrived"}}}}';
        CREATE VIEW s._checks.empty_v AS SELECT k FROM s.t WHERE v IS NULL"#
    );
    let made = l
        .write("agent:a", "compare the file with the loaded table", &sql)
        .await
        .unwrap();
    assert_eq!(made.state_after_call.checks.len(), 1, "{made:?}");
    let check = "SELECT scope, pending, rows_found, snapshot_id FROM gloss.checks('s') WHERE object_name = 'missing'";
    let contract =
        "SELECT result FROM gloss.contract('s') WHERE part = '_checks' AND object_name = 'missing'";
    assert_eq!(l.rows(check).await[0]["pending"], true);
    assert_eq!(l.rows(contract).await[0]["result"]["pending"], true);

    let rows = "k,n,v\n4,d,0.4\n";
    let loaded = l.load(rows).await;
    assert!(loaded.failed_after_call.is_empty(), "{loaded:?}");
    assert!(
        loaded
            .state_after_call
            .checks
            .iter()
            .any(|r| r["check"] == "s._checks.missing" && r["rows_found"] == 1)
    );
    let first = l.rows(check).await;
    assert_eq!(first[0]["scope"], "delivery");
    assert_eq!(first[0]["rows_found"], 1);
    assert_eq!(
        first[0]["snapshot_id"],
        l.rows("SELECT snapshot_id FROM gloss.results('s') WHERE kind = 'build'")
            .await[0]["snapshot_id"]
    );

    l.file("expected.csv", "k\n4\n");
    assert!(l.rows("FROM s._checks.missing").await.is_empty());
    l.write(
        "agent:a",
        "unrelated view",
        "CREATE VIEW s.other AS SELECT 1 AS i",
    )
    .await
    .unwrap();
    assert_eq!(l.rows(check).await, first);
    let changed = l
        .write("agent:a", "correct a value", "UPDATE s.t SET v = NULL")
        .await
        .unwrap();
    assert_eq!(changed.state_after_call.checks.len(), 1, "{changed:?}");
    assert_eq!(
        changed.state_after_call.checks[0]["check"],
        "s._checks.empty_v"
    );
    assert_eq!(changed.state_after_call.checks[0]["rows_found"], 1);
    assert_eq!(l.rows(check).await, first);
    let start = glossdb_engine::start::workspace(l.dir.path());
    drop(l.lake);
    l.lake = glossdb_core::Lake::open(&start, common::limits(120)).unwrap();
    assert_eq!(l.rows(check).await, first);
    let saved = &l.rows(contract).await[0]["result"];
    assert_eq!(saved["rows_found"], 1);
    assert_eq!(saved["snapshot_id"], first[0]["snapshot_id"]);

    // A new delivery can change the check even when the table stays identical.
    let same = l.load("k,n,v\n4,d,\n").await;
    assert!(
        same.state_after_call
            .checks
            .iter()
            .any(|r| r["check"] == "s._checks.missing" && r["rows_found"] == 0),
        "{same:?}"
    );
    assert_eq!(l.rows(check).await[0]["rows_found"], 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_check_distinguishes_a_failed_load_a_new_definition_and_a_check_error() {
    let l = lake();
    l.source().await;
    let file = l.file("bad.csv", "k\n1\n");
    let sql = format!(
        r#"
        CREATE VIEW s._checks.bad AS FROM read_csv('{file}');
        COMMENT ON VIEW s._checks.bad IS '{{"check":{{"scope":"delivery"}}}}'"#
    );
    l.write("agent:a", "a file-only check", &sql).await.unwrap();
    let check = "SELECT pending, rows_found, error, snapshot_id FROM gloss.checks('s')";
    let rows = "k,n,v\n1,a,0.2\n";
    l.load(rows).await;
    let first = l.rows(check).await;
    assert_eq!(first[0]["rows_found"], 1);
    l.file("bad.csv", "k\n2\n3\n");
    let failed = l.load("k,n\n1,a\n").await;
    assert_eq!(failed.failed_after_call[0]["kind"], "build", "{failed:?}");
    assert!(failed.state_after_call.checks.is_empty());
    assert_eq!(l.rows(check).await, first);

    l.write(
        "agent:a",
        "a different rule",
        "CREATE OR REPLACE VIEW s._checks.bad AS SELECT * FROM s.t WHERE error('broken check')",
    )
    .await
    .unwrap();
    let pending = l.rows(check).await;
    assert_eq!(pending[0]["pending"], true);
    assert!(pending[0]["rows_found"].is_null());
    let loaded = l.load(rows).await;
    assert!(loaded.failed_after_call.is_empty(), "{loaded:?}");
    let broken = l.rows(check).await;
    assert_eq!(broken[0]["pending"], false);
    assert!(broken[0]["error"].is_string());
    assert_eq!(
        broken[0]["error"],
        loaded.state_after_call.checks[0]["error"]
    );
}
