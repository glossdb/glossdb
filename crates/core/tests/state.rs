//! The answer to a writing call: the state, computed fresh, of what the call touched. Nothing is refused.

mod common;
use common::lake;
use glossdb_engine::Code;
use glossdb_engine::Row;

fn number(rows: &[Row], key: &str, name: &str, value: &str) -> Option<i64> {
    rows.iter()
        .find(|r| r[key].as_str().is_some_and(|k| k.ends_with(name)))
        .and_then(|r| r[value].as_i64())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stated_filter_and_a_new_check_are_red_in_the_answer_of_the_call_that_adds_them() {
    let l = lake();
    l.source().await;
    let answer = l.write("agent:a", "v is needed", "
        COMMENT ON COLUMN s.t.v IS '{\"required\": true}';
        CREATE VIEW s._checks.v_missing AS SELECT k FROM s.t WHERE v IS NULL;
        COMMENT ON VIEW s._checks.v_missing IS '{\"check\": {\"rule\": \"r\", \"severity\": \"major\"}}'").await.unwrap();
    let state = &answer.state_after_call;
    assert_eq!(
        number(&state.checks, "check", "v_missing", "rows_found"),
        Some(1),
        "{state:?}"
    );
    assert_eq!(state.filters_broken.len(), 1, "{state:?}");
    assert_eq!(state.filters_broken[0]["rows"], 1);
    // each row of the table with the filters it breaks, as a view
    let rows = l
        .rows("SELECT k, len(breaks) AS n FROM s._checks.t_checked ORDER BY k")
        .await;
    assert_eq!(
        rows.iter()
            .map(|r| r["n"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        [0, 1, 0]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_load_answers_with_the_checks_that_read_its_table_and_with_none_where_no_row_changed() {
    let l = lake();
    l.source().await;
    l.write("agent:a", "v is needed", "
        CREATE VIEW s._checks.v_missing AS SELECT k FROM s.t WHERE v IS NULL;
        COMMENT ON VIEW s._checks.v_missing IS '{\"check\": {\"rule\": \"r\", \"severity\": \"major\"}}'").await.unwrap();
    let answer = l.load("k,n,v\n1,a,\n2,b,\n3,c,0.1\n").await;
    let found = number(
        &answer.state_after_call.checks,
        "check",
        "v_missing",
        "rows_found",
    );
    assert_eq!(found, Some(2), "{:?}", answer.state_after_call);
    // a delivery that changed no row changed nothing a check reads: none is run
    let same = l.load("k,n,v\n1,a,\n2,b,\n3,c,0.1\n").await;
    assert!(
        same.state_after_call.checks.is_empty(),
        "{:?}",
        same.state_after_call
    );
    assert_eq!(same.state_after_call.load_changed[0]["rows_came"], 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contract_is_a_view_whose_state_is_read_when_asked_now_or_as_of_a_snapshot() {
    let l = lake();
    l.source().await;
    let made = l
        .write(
            "agent:a",
            "an output",
            "
        CREATE SCHEMA c;
        INSERT INTO c._gloss.schema_comment VALUES ('{\"purpose\": \"p\", \"owner\": \"o\"}'); CREATE SCHEMA c._checks;
        CREATE VIEW c.out AS SELECT k, n, v FROM s.t;
        COMMENT ON VIEW c.out IS '{\"grain\": \"one k\", \"key\": [\"k\"]}';
        COMMENT ON COLUMN c.out.v IS '{\"required\": true}'",
        )
        .await
        .unwrap();
    assert_eq!(
        made.state_after_call.filters_broken[0]["rows"], 1,
        "{:?}",
        made.state_after_call
    );
    let then = made.snapshot_id.unwrap();
    let loaded = l.load("k,n,v\n1,a,0.2\n2,b,0.3\n3,c,0.1\n").await;
    // the load touched the source's table: the output above it is in the answer only if it broke
    assert!(loaded.state_after_call.views_broken.is_empty());
    assert_eq!(
        l.rows("SELECT count(*) FILTER (len(breaks) > 0) AS n FROM c._checks.out_checked")
            .await[0]["n"],
        0
    );
    // the row view as of the snapshot that wrote it: the filter of then on the rows of then
    let written = l.rows("SELECT max(snapshot_id) AS n FROM lake.snapshots() WHERE snapshot_id < (SELECT max(snapshot_id) FROM lake.snapshots() WHERE author = 'person:p')").await[0]["n"].as_i64().unwrap();
    assert_eq!(l.rows(&format!("SELECT count(*) FILTER (len(breaks) > 0) AS n FROM c._checks.out_checked AT (VERSION => {written})")).await[0]["n"], 1);
    let missing = "SELECT count(*) AS n FROM c.out";
    assert_eq!(
        l.rows(&format!("{missing} WHERE v IS NULL")).await[0]["n"],
        0
    );
    assert_eq!(
        l.rows(&format!("{missing} AT (VERSION => {then}) WHERE v IS NULL"))
            .await[0]["n"],
        1
    );
    assert_eq!(
        l.rows("SELECT count(*) AS n FROM gloss.contract('c')")
            .await[0]["n"],
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_column_shows_every_view_above_it_as_broken_and_the_alarm_names_them() {
    let l = lake();
    l.source().await;
    l.write("agent:a", "an output and a check on it", "
        CREATE SCHEMA c; CREATE SCHEMA c._checks;
        CREATE VIEW c.out AS SELECT k, v FROM s.t;
        CREATE VIEW c._checks.v_missing AS SELECT k FROM c.out WHERE v IS NULL;
        COMMENT ON VIEW c._checks.v_missing IS '{\"check\": {\"rule\": \"r\", \"severity\": \"minor\"}}'").await.unwrap();
    let answer = l
        .write(
            "agent:a",
            "v is no longer delivered",
            "ALTER TABLE s.t DROP COLUMN v",
        )
        .await
        .unwrap();
    let state = &answer.state_after_call;
    // the output, and the check that reads the output
    let broken: Vec<&str> = state
        .views_broken
        .iter()
        .filter_map(|v| v["view"].as_str())
        .collect();
    assert!(
        broken.contains(&"c.out") && broken.contains(&"c._checks.v_missing"),
        "{state:?}"
    );
    let alarm = l.rows("FROM gloss.broken_views('c')").await;
    // the alarm names the view that names the column
    assert!(
        alarm.iter().any(|a| a["schema_name"] == "c"
            && a["object_name"] == "out"
            && a["column_name"] == "v"),
        "{alarm:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_column_is_matched_by_its_table_not_by_its_name() {
    let l = lake();
    l.source().await;
    // two tables with a column `v`; one view reads both, one only the table that keeps it
    l.write(
        "agent:a",
        "a second table and two outputs",
        "CREATE TABLE s.u AS SELECT k, v FROM s.t;
         CREATE SCHEMA c;
         CREATE VIEW c.two AS SELECT t.k, t.v AS tv, u.v AS uv FROM s.t t JOIN s.u u ON u.k = t.k;
         CREATE VIEW c.other AS SELECT t.k, u.v FROM s.t t JOIN s.u u ON u.k = t.k;
         CREATE VIEW c.filtered AS SELECT k FROM s.t WHERE v > 0",
    )
    .await
    .unwrap();
    l.write(
        "agent:a",
        "v is no longer delivered",
        "ALTER TABLE s.t DROP COLUMN v",
    )
    .await
    .unwrap();
    let named: Vec<String> = l
        .rows("SELECT object_name FROM gloss.broken_views('c') WHERE (in_object, column_name) = ('t', 'v') ORDER BY 1")
        .await
        .iter()
        .map(|r| r["object_name"].as_str().unwrap().to_string())
        .collect();
    // `other` reads s.t and a column `v`, but of s.u: it is not named. A column used only in a filter is
    assert_eq!(named, ["filtered", "two"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_refused_a_fact_the_vocabulary_does_not_know_is_in_the_answer() {
    let l = lake();
    l.source().await;
    let words = l
        .write(
            "agent:a",
            "in words",
            "COMMENT ON TABLE s.t IS 'what it is, in plain words'",
        )
        .await
        .unwrap();
    assert!(words.state_after_call.facts_not_understood.is_empty());
    let fact = l.rows("SELECT property FROM gloss.facts('s') WHERE part = '' AND object_name = 't' AND column_name = ''").await;
    assert_eq!(fact[0]["property"], "description");
    let wrong = l
        .write(
            "agent:a",
            "a misspelt property and a value of the wrong type",
            "COMMENT ON COLUMN s.t.n IS '{\"allowed_values\": 5, \"requierd\": true}'",
        )
        .await
        .unwrap();
    assert_eq!(
        wrong.state_after_call.facts_not_understood.len(),
        2,
        "{:?}",
        wrong.state_after_call
    );
    assert!(wrong.snapshot_id.is_some());
    let fixed = l
        .write(
            "agent:a",
            "corrected",
            "COMMENT ON COLUMN s.t.n IS '{\"allowed_values\": [\"a\", \"b\"], \"required\": true}'",
        )
        .await
        .unwrap();
    assert!(fixed.state_after_call.facts_not_understood.is_empty());
    assert_eq!(
        fixed.state_after_call.filters_broken.len(),
        1,
        "{:?}",
        fixed.state_after_call
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_filter_may_name_another_column_of_the_row() {
    let l = lake();
    l.file("t.csv", "k,n,v,w\n1,a,0.2,0.1\n2,b,0.1,0.3\n");
    l.source().await;
    l.load("k,n,v,w\n1,a,0.2,0.1\n2,b,0.1,0.3\n").await;
    let answer = l
        .write(
            "person:p",
            "w may not be above v",
            "COMMENT ON COLUMN s.t.w IS '{\"maximum\": {\"column\": \"v\"}}'",
        )
        .await
        .unwrap();
    assert_eq!(
        answer.state_after_call.filters_broken[0]["rows"], 1,
        "{:?}",
        answer.state_after_call
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replaced_view_and_a_renamed_table_keep_their_facts() {
    let l = lake();
    l.source().await;
    l.write("agent:a", "a check", "
        CREATE VIEW s._checks.v_missing AS SELECT k FROM s.t WHERE v IS NULL;
        COMMENT ON VIEW s._checks.v_missing IS '{\"check\": {\"rule\": \"r\", \"severity\": \"major\"}}';
        CREATE TABLE s.x (a BIGINT); COMMENT ON TABLE s.x IS '{\"description\": \"d\"}'").await.unwrap();
    l.write(
        "agent:a",
        "the check names more",
        "CREATE OR REPLACE VIEW s._checks.v_missing AS SELECT k, n FROM s.t WHERE v IS NULL",
    )
    .await
    .unwrap();
    l.write("agent:a", "a better name", "ALTER TABLE s.x RENAME TO y")
        .await
        .unwrap();
    assert_eq!(
        l.rows("SELECT count(*) AS n FROM gloss.checks('s') WHERE object_name = 'v_missing'")
            .await[0]["n"],
        1
    );
    assert_eq!(l.rows("SELECT count(*) AS n FROM gloss.facts('s') WHERE object_name = 'y' AND property = 'description'").await[0]["n"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_of_a_with_clause_is_not_something_a_view_reads() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "an output",
        "CREATE SCHEMA c; CREATE VIEW c.o AS WITH w AS (SELECT k FROM s.t) SELECT k FROM w",
    )
    .await
    .unwrap();
    let read = l.rows("SELECT schema_name AS in_schema, object_name AS in_object FROM gloss.upstream('c', 'o')").await;
    assert_eq!(read.len(), 1, "{read:?}");
    assert_eq!(read[0]["in_object"], "t");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stated_relationship_marks_the_rows_that_find_no_row_on_the_other_side() {
    let l = lake();
    l.source().await;
    let made = l
        .write(
            "agent:a",
            "n refers to the codes",
            "
        CREATE TABLE s.c AS SELECT unnest(['a', 'b']) AS n;
        COMMENT ON COLUMN s.t.n IS '{\"references\": {\"table\": \"s.c\", \"column\": \"n\"}}'",
        )
        .await
        .unwrap();
    let state = &made.state_after_call;
    assert!(state.facts_not_understood.is_empty(), "{state:?}");
    // the source's rows hold a, b and c: one finds no code
    assert_eq!(state.filters_broken.len(), 1, "{state:?}");
    assert_eq!(state.filters_broken[0]["rows"], 1);
    // the other side changes: the answer of that call gives the relationship's state
    let fixed = l
        .write("agent:a", "a code more", "INSERT INTO s.c VALUES ('c')")
        .await
        .unwrap();
    assert!(
        fixed.state_after_call.filters_broken.is_empty(),
        "{:?}",
        fixed.state_after_call
    );
    // and as of the snapshot before that call, the row is still marked
    let then = fixed.snapshot_id.unwrap() - 1;
    let was = l
        .rows(&format!(
            "SELECT count(*) FILTER (len(breaks) > 0) AS n FROM s._checks.t_checked AT (VERSION => {then})"
        ))
        .await;
    assert_eq!(was[0]["n"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_reads_on_a_table_measure_whether_two_columns_relate_and_what_could_be_a_key() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "codes",
        "CREATE TABLE s.c AS SELECT unnest(['a', 'a', 'b', 'z']) AS n",
    )
    .await
    .unwrap();
    let overlap = l.rows("FROM gloss.value_overlap('s.t', n, 's.c', n)").await;
    assert_eq!(overlap[0]["shared_values"], 2);
    assert_eq!(overlap[0]["a_rows_outside"], 1);
    assert_eq!(overlap[0]["a_most_rows_per_value"], 1);
    assert_eq!(overlap[0]["b_most_rows_per_value"], 2);
    let orphans = l.rows("FROM gloss.orphans('s.t', n, 's.c', n)").await;
    assert_eq!(orphans.len(), 1);
    let keys = l
        .rows("SELECT column_name FROM gloss.key_candidate('s.t') ORDER BY 1")
        .await;
    assert!(keys.iter().any(|r| r["column_name"] == "k"), "{keys:?}");
    assert!(l.rows("FROM gloss.key_repeats('s.t', k)").await.is_empty());
    assert!(!l.rows("FROM gloss.text_shape('s.t')").await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_output_whose_stated_key_repeats_breaks_it_in_the_answer() {
    let l = lake();
    l.source().await;
    let answer = l
        .write(
            "agent:a",
            "an output by n",
            "CREATE SCHEMA c; CREATE SCHEMA c._checks;
             CREATE VIEW c.out AS SELECT 1 AS one, k FROM s.t;
             COMMENT ON VIEW c.out IS '{\"key\": [\"one\"]}'",
        )
        .await
        .unwrap();
    let broken = &answer.state_after_call.filters_broken;
    assert!(
        broken
            .iter()
            .any(|r| r["table"] == "c.out" && r["filter"] == "key: repeats" && r["rows"] == 3),
        "{:?}",
        answer.state_after_call
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_filter_the_engine_refused_is_no_longer_reported_once_it_is_corrected() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "codes",
        "CREATE TABLE s.c AS SELECT unnest(['a', 'b']) AS n",
    )
    .await
    .unwrap();
    let wrong = l
        .write(
            "agent:a",
            "a reference",
            "COMMENT ON COLUMN s.t.n IS '{\"references\": {\"table\": \"s.c\", \"column\": \"nope\"}}'",
        )
        .await
        .unwrap();
    assert_eq!(wrong.failed_after_call.len(), 1);
    let corrected = l
        .write(
            "agent:a",
            "the reference, corrected",
            "COMMENT ON COLUMN s.t.n IS '{\"references\": {\"table\": \"s.c\", \"column\": \"n\"}}'",
        )
        .await
        .unwrap();
    assert!(corrected.failed_after_call.is_empty());
    let later = l
        .write(
            "agent:a",
            "something else",
            "COMMENT ON COLUMN s.t.k IS '{\"description\": \"x\"}'",
        )
        .await
        .unwrap();
    assert!(later.failed_after_call.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contracts_document_lists_an_output_that_is_a_view_with_its_columns() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "a contract",
        "CREATE SCHEMA c;
         INSERT INTO c._gloss.schema_comment VALUES ('{\"purpose\": \"p\", \"owner\": \"o\"}'); CREATE VIEW c.o AS SELECT k, n AS code FROM s.t;
         COMMENT ON VIEW c.o IS '{\"description\": \"one row per k\", \"key\": [\"k\"]}'",
    )
    .await
    .unwrap();
    let doc = l
        .rows(
            "SELECT document->'schema'->0->>'name' AS output, document->'schema'->0->>'physicalType' AS kind,
                    json_array_length(document->'schema'->0->'properties')::INT AS columns
             FROM gloss.odcs('c')",
        )
        .await;
    assert_eq!(doc[0]["output"], "o");
    assert_eq!(doc[0]["kind"], "view");
    assert_eq!(doc[0]["columns"], 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contracts_document_states_a_columns_terms_where_the_standard_takes_them() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "a contract",
        "CREATE SCHEMA c;
         INSERT INTO c._gloss.schema_comment VALUES ('{\"purpose\": \"p\", \"owner\": \"o\"}');
         CREATE VIEW c.o AS SELECT k::BIGINT AS k, 'a' AS code, 1.5::DOUBLE AS amount, DATE '2020-01-01' AS d FROM s.t;
         COMMENT ON VIEW c.o IS '{\"description\": \"one row per k\", \"key\": [\"k\"]}';
         COMMENT ON COLUMN c.o.code IS '{\"allowed_values\": [\"a\", \"b\"], \"pattern\": \"^[a-z]$\", \"codes\": {\"b\": \"second\"}, \"role\": \"dimension\"}';
         COMMENT ON COLUMN c.o.amount IS '{\"minimum\": 0, \"unit\": \"u\", \"role\": \"measure\", \"additivity\": \"additive\", \"derivation\": \"v * 2\"}';
         CREATE SCHEMA c._checks; CREATE VIEW c._checks.neg AS SELECT k FROM c.o WHERE amount < 0;
         COMMENT ON VIEW c._checks.neg IS '{\"check\": {\"rule\": \"r\", \"severity\": \"major\", \"dimension\": \"accuracy\"}}';
         COMMENT ON COLUMN c.o.d IS '{\"minimum\": \"2020-01-01\"}'",
    )
    .await
    .unwrap();
    let doc = l
        .rows(
            "WITH p AS (SELECT document->'schema'->0->'properties' AS p FROM gloss.odcs('c'))
             SELECT p->0->>'logicalType' AS key_type, (p->0->>'primaryKeyPosition')::INT AS key_position,
                    p->1->>'logicalType' AS code_type, p->1->'enum'->1->>'value' AS second_value,
                    p->1->'logicalTypeOptions'->>'pattern' AS pattern,
                    json_type(p->2->'logicalTypeOptions'->'minimum') AS number_limit, p->2->>'unit' AS unit,
                    p->2->'customProperties'->0->>'value' AS unit_stated,
                    p->2->'customProperties'->2->>'value' AS adds, p->2->>'transformLogic' AS made,
                    p->1->'enum'->1->>'label' AS second_label, p->1->'enum'->0->>'label' AS first_label,
                    (SELECT document->'schema'->0->'quality'->0->>'dimension' FROM gloss.odcs('c')) AS quality_of,
                    json_type(p->3->'logicalTypeOptions'->'minimum') AS date_limit,
                    (p->0->'logicalTypeOptions') IS NULL AS no_empty_options
             FROM p",
        )
        .await;
    assert_eq!(doc[0]["key_type"], "integer");
    assert_eq!(doc[0]["key_position"], 1);
    assert_eq!(doc[0]["code_type"], "string");
    assert_eq!(doc[0]["second_value"], "b");
    assert_eq!(doc[0]["pattern"], "^[a-z]$");
    assert_eq!(doc[0]["number_limit"], "DOUBLE");
    assert!(doc[0]["unit"].is_null());
    assert_eq!(doc[0]["unit_stated"], "u");
    assert_eq!(doc[0]["adds"], "additive");
    assert_eq!(doc[0]["made"], "v * 2");
    assert_eq!(doc[0]["second_label"], "second");
    assert!(doc[0]["first_label"].is_null());
    assert_eq!(doc[0]["quality_of"], "accuracy");
    assert_eq!(doc[0]["date_limit"], "VARCHAR");
    assert_eq!(doc[0]["no_empty_options"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_of_the_model_is_not_stated_is_listed_for_an_output_and_what_it_reads() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "a contract",
        "CREATE SCHEMA c;
         INSERT INTO c._gloss.schema_comment VALUES ('{\"purpose\": \"p\", \"owner\": \"o\"}'); CREATE VIEW c.o AS SELECT k, v FROM s.t;
         COMMENT ON VIEW c.o IS '{\"grain\": \"one row per k\", \"role\": \"fact\"}';
         COMMENT ON COLUMN c.o.k IS '{\"role\": \"key\"}';
         COMMENT ON COLUMN c.o.v IS '{\"role\": \"measure\", \"unit\": \"u\"}'",
    )
    .await
    .unwrap();
    let missing = "SELECT column_name, property FROM gloss.unspecified('c') WHERE object_name = 'o' ORDER BY ALL";
    let rows = l.rows(missing).await;
    let said: Vec<(&str, &str)> = rows
        .iter()
        .map(|r| {
            (
                r["column_name"].as_str().unwrap(),
                r["property"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(said, [("", "fact_type"), ("v", "additivity")]);
    // the table the output reads is listed too; a table nothing reads is not
    let read = l
        .rows("SELECT DISTINCT object_name FROM gloss.unspecified('s')")
        .await;
    assert_eq!(read.len(), 1);
    assert_eq!(read[0]["object_name"], "t");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fact_on_a_column_ends_when_the_output_is_replaced_without_it() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "an output",
        "CREATE SCHEMA c;
         INSERT INTO c._gloss.schema_comment VALUES ('{\"purpose\": \"p\", \"owner\": \"o\"}'); CREATE VIEW c.o AS SELECT k, n AS code, v AS draft FROM s.t;
         COMMENT ON COLUMN c.o.draft IS '{\"description\": \"a draft\"}';
         COMMENT ON COLUMN c.o.code IS '{\"description\": \"a code\"}'",
    )
    .await
    .unwrap();
    let terms =
        "SELECT column_name FROM gloss.facts('c') WHERE part = '' AND column_name <> '' ORDER BY 1";
    assert_eq!(l.rows(terms).await.len(), 2);
    l.write(
        "agent:a",
        "without the draft",
        "CREATE OR REPLACE VIEW c.o AS SELECT k, n AS code FROM s.t",
    )
    .await
    .unwrap();
    let left = l.rows(terms).await;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["column_name"], "code");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_row_view_is_no_longer_reported_when_its_output_is_gone() {
    let l = lake();
    l.source().await;
    let wrong = l
        .write(
            "agent:a",
            "an output with a reference to nothing",
            "CREATE SCHEMA c; CREATE SCHEMA c._checks; CREATE VIEW c.o AS SELECT k, n AS code FROM s.t;
             COMMENT ON COLUMN c.o.code IS '{\"references\": {\"table\": \"s.t\", \"column\": \"nope\"}}'",
        )
        .await
        .unwrap();
    assert_eq!(wrong.failed_after_call.len(), 1);
    let gone = l
        .write(
            "agent:a",
            "under another name",
            "DROP VIEW c.o; CREATE VIEW c.o2 AS SELECT k, n AS code FROM s.t",
        )
        .await
        .unwrap();
    assert!(gone.failed_after_call.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_row_view_goes_with_its_output() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "an output",
        "CREATE SCHEMA c; CREATE SCHEMA c._checks; CREATE VIEW c.o AS SELECT k, n AS code FROM s.t",
    )
    .await
    .unwrap();
    let row_views =
        "SELECT object_name FROM gloss.objects WHERE schema_name = 'c' AND part = '_checks'";
    assert_eq!(l.rows(row_views).await[0]["object_name"], "o_checked");
    l.write(
        "agent:a",
        "under another name",
        "DROP VIEW c.o; CREATE VIEW c.o2 AS SELECT k, n AS code FROM s.t",
    )
    .await
    .unwrap();
    let left = l.rows(row_views).await;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["object_name"], "o2_checked");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remark_on_a_question_leaves_it_open_and_a_decision_closes_it() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "a question",
        "INSERT INTO s._gloss.question (question_id, subjects, question) VALUES ('q', [['s', 't']], 'which?')",
    )
    .await
    .unwrap();
    l.write(
        "person:p",
        "not mine",
        "INSERT INTO s._gloss.remark VALUES ('q', 'I do not know; ask whoever keeps the source')",
    )
    .await
    .unwrap();
    let open = l
        .rows("SELECT question_id, remarks[1].\"by\" AS said_by, len(remarks) AS n FROM gloss.open_questions('s')")
        .await;
    assert_eq!(open.len(), 1);
    assert_eq!(open[0]["said_by"], "person:p");
    assert_eq!(open[0]["n"], 1);
    l.write(
        "person:o",
        "decided",
        "INSERT INTO s._gloss.decision (question_id, answer) VALUES ('q', 'confirmed')",
    )
    .await
    .unwrap();
    assert!(l.rows("FROM gloss.open_questions('s')").await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_views_lineage_is_read_when_asked_also_after_a_rename_and_for_a_row_view_of_the_server() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "an output over a step",
        "CREATE SCHEMA c; CREATE SCHEMA c._build;
         CREATE VIEW c._build.step AS SELECT k, v * 2 AS double FROM s.t WHERE n <> 'x';
         CREATE VIEW c.o AS SELECT b.k, b.double, t.n FROM c._build.step b JOIN lake.s.t t ON t.k = b.k",
    )
    .await
    .unwrap();
    // nothing was kept of the views when they were made: no table for it
    assert!(
        l.rows("FROM duckdb_tables() WHERE database_name = 'lake' AND table_name = 'reading'")
            .await
            .is_empty()
    );
    let double = |view: &'static str| {
        let l = &l;
        async move {
            l.rows(&format!(
                "SELECT in_schema || '.' || in_object || '.' || in_column AS source FROM gloss.column_lineage('c', '{view}') WHERE (column_name, basis) = ('double', 'value')"
            ))
            .await
        }
    };
    assert_eq!(double("o").await[0]["source"], "s.t.v");
    // a renamed view is read under its new name: there is nothing to carry along
    l.write("agent:a", "a better name", "ALTER VIEW c.o RENAME TO out")
        .await
        .unwrap();
    assert_eq!(double("out").await[0]["source"], "s.t.v");
    assert!(double("o").await.is_empty());
    // a row view the server writes is read like a caller's view
    l.write(
        "agent:a",
        "a filter",
        "COMMENT ON COLUMN s.t.v IS '{\"required\": true}'",
    )
    .await
    .unwrap();
    let checked = l
        .rows("SELECT count(*) AS columns, count(*) FILTER (basis = 'not read') AS not_read FROM gloss.column_lineage('s', 't_checked', of_part := '_checks') WHERE in_object = 't'")
        .await;
    assert!(checked[0]["columns"].as_i64().unwrap() >= 3, "{checked:?}");
    assert_eq!(checked[0]["not_read"], 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_creates_something_and_cannot_be_read_does_not_enter_the_lake() {
    let l = lake();
    l.source().await;
    // the engine takes this view; polyglot does not read its statement
    let refused = l
        .write(
            "agent:a",
            "an output",
            "CREATE SCHEMA c; CREATE VIEW c.u AS SELECT k FROM s.t WHERE k IN (FROM s.t SELECT k)",
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code, Code::Statement);
    assert_eq!(refused.statement, Some(2));
    assert!(refused.engine.is_none());
    // nothing of the call is in the lake
    assert!(
        l.rows("FROM gloss.schemas WHERE schema_name = 'c'")
            .await
            .is_empty()
    );
    // the same holds for a table: what creates something enters only when it is read
    let refused = l
        .write(
            "agent:a",
            "a table",
            "CREATE SCHEMA c; CREATE TABLE c.p AS FROM s.t",
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code, Code::Statement);
    assert!(refused.engine.is_none());
    // written so that it is read, it enters
    l.write(
        "agent:a",
        "a table",
        "CREATE SCHEMA c; CREATE TABLE c.p AS SELECT * FROM s.t",
    )
    .await
    .unwrap();
    // what the engine itself refuses is answered with the engine's error
    let engine = l
        .write("agent:a", "a mistake", "CREATE TABLE c.q AS FROM s.nowhere")
        .await
        .unwrap_err();
    assert!(engine.engine.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_view_over_a_long_chain_is_read_and_one_too_deep_is_refused_without_ending_the_process() {
    let l = lake();
    l.source().await;
    let chain = |branches: usize| {
        format!(
            "CREATE VIEW c.v{branches} AS {}",
            vec!["SELECT k, n FROM s.t"; branches].join(" UNION ALL ")
        )
    };
    l.write("agent:a", "a contract", "CREATE SCHEMA c")
        .await
        .unwrap();
    // 200 branches ended the process when polyglot ran on the thread of the call
    l.write("agent:a", "a long chain", &chain(200))
        .await
        .unwrap();
    let read = l
        .rows("SELECT count(*) AS columns FROM gloss.columns WHERE (schema_name, object_name) = ('c', 'v200')")
        .await;
    assert_eq!(read[0]["columns"], 2);
    // deeper than polyglot reads: its own guard answers, and the view does not enter
    let refused = l
        .write("agent:a", "too deep", &chain(1000))
        .await
        .unwrap_err();
    assert_eq!(refused.code, Code::Statement);
    assert!(refused.engine.is_none());
    // the process is still there
    assert_eq!(l.rows("SELECT count(*) AS n FROM s.t").await[0]["n"], 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_columns_of_a_view_and_who_reads_whom_follow_each_change_of_a_definition() {
    let l = lake();
    l.source().await;
    l.load("k,n,v\n1,a,0.2\n").await;
    l.write("agent:a", "an output over a step", "
        CREATE SCHEMA c; CREATE SCHEMA c._build;
        CREATE VIEW c._build.step AS SELECT * FROM s.t; CREATE VIEW c.o AS SELECT * FROM c._build.step").await.unwrap();
    let columns = "SELECT coalesce(list(column_name ORDER BY column_order), [])::VARCHAR AS c FROM gloss.columns WHERE (schema_name, part, object_name) = ('c', '', 'o')";
    let above = "SELECT coalesce(string_agg(object_name || ' ' || distance, ', ' ORDER BY distance), '') AS d FROM gloss.downstream('s', 't') WHERE schema_name = 'c'";
    assert_eq!(l.rows(columns).await[0]["c"], "[k, n, v]");
    assert_eq!(l.rows(above).await[0]["d"], "step 1, o 2");
    // a column the table gets reaches the view two steps above it
    l.write(
        "agent:a",
        "a new column",
        "ALTER TABLE s.t ADD COLUMN w INTEGER",
    )
    .await
    .unwrap();
    assert_eq!(l.rows(columns).await[0]["c"], "[k, n, v, w]");
    // a replaced step reads something else: the table is no longer read, the output has the step's columns
    l.write("agent:a", "another step", "
        CREATE TABLE c.other AS SELECT 1 AS k; CREATE OR REPLACE VIEW c._build.step AS SELECT k FROM c.other").await.unwrap();
    assert_eq!(l.rows(above).await[0]["d"], "");
    assert_eq!(l.rows(columns).await[0]["c"], "[k]");
    let below = l.rows("SELECT string_agg(object_name || ' ' || distance, ', ' ORDER BY distance) AS u FROM gloss.upstream('c', 'o')").await;
    assert_eq!(below[0]["u"], "step 1, other 2");
    // a view the engine no longer accepts has no columns, and says so in the answer of the call that broke it
    let broke = l
        .write("agent:a", "the table goes", "DROP TABLE c.other")
        .await
        .unwrap();
    assert_eq!(l.rows(columns).await[0]["c"], "[]");
    assert_eq!(
        broke.state_after_call.views_broken.len(),
        2,
        "{:?}",
        broke.state_after_call
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stated_fact_runs_no_check_and_changed_rows_run_the_checks_above_them_through_a_view() {
    let l = lake();
    l.source().await;
    l.load("k,n,v\n1,a,0.2\n2,b,\n").await;
    let made = l.write("agent:a", "an output and a check on it", "
        CREATE SCHEMA c; CREATE SCHEMA c._checks; CREATE VIEW c.o AS SELECT k, v FROM s.t;
        CREATE VIEW c._checks.v_missing AS SELECT k FROM c.o WHERE v IS NULL;
        COMMENT ON VIEW c._checks.v_missing IS '{\"check\": {\"rule\": \"r\", \"severity\": \"major\"}}'").await.unwrap();
    assert_eq!(
        number(
            &made.state_after_call.checks,
            "check",
            "v_missing",
            "rows_found"
        ),
        Some(1)
    );
    // a fact changes no row: nothing is read for the answer
    let said = l
        .write(
            "agent:a",
            "a unit",
            "COMMENT ON COLUMN c.o.v IS '{\"unit\": \"EUR\"}'",
        )
        .await
        .unwrap();
    let state = &said.state_after_call;
    assert!(
        state.checks.is_empty() && state.tables.is_empty() && state.filters_broken.is_empty(),
        "{state:?}"
    );
    // rows of the table changed: the check reads them through the output
    let loaded = l.load("k,n,v\n1,a,0.2\n2,b,\n3,c,\n").await;
    assert_eq!(
        number(
            &loaded.state_after_call.checks,
            "check",
            "v_missing",
            "rows_found"
        ),
        Some(2),
        "{:?}",
        loaded.state_after_call
    );
}
