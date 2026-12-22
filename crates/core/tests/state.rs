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
    let answer = l
        .write(
            "agent:a",
            "v is needed",
            "
        COMMENT ON COLUMN s.t.v IS '{\"required\": true}';
        CREATE VIEW s._checks.v_missing AS SELECT k FROM s.t WHERE v IS NULL",
        )
        .await
        .unwrap();
    let state = &answer.state_after_call;
    assert_eq!(
        number(&state.checks, "check", "v_missing", "rows_found"),
        Some(1),
        "{state:?}"
    );
    assert_eq!(state.rules_violated.len(), 1, "{state:?}");
    assert_eq!(state.rules_violated[0]["rows"], 1);
    // each row of the table with the filters it breaks, as a view
    let rows = l
        .rows("SELECT k, len(violations) AS n FROM s._rows.t ORDER BY k")
        .await;
    assert_eq!(
        rows.iter()
            .map(|r| r["n"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        [0, 1, 0]
    );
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
        INSERT INTO c._gloss.schema_comment VALUES ('{\"specification\": \"p\", \"owner\": \"o\"}'); CREATE SCHEMA c._checks;
        CREATE VIEW c.out AS SELECT k, n, v FROM s.t;
        COMMENT ON VIEW c.out IS '{\"grain\": \"one k\", \"key\": [\"k\"]}';
        COMMENT ON COLUMN c.out.v IS '{\"required\": true}'",
        )
        .await
        .unwrap();
    assert_eq!(
        made.state_after_call.rules_violated[0]["rows"], 1,
        "{:?}",
        made.state_after_call
    );
    let then = made.snapshot_id.unwrap();
    let loaded = l.load("k,n,v\n1,a,0.2\n2,b,0.3\n3,c,0.1\n").await;
    // the load touched the source's table: the output above it is in the answer only if it broke
    assert!(loaded.state_after_call.views_broken.is_empty());
    assert_eq!(
        l.rows("SELECT count(*) FILTER (len(violations) > 0) AS n FROM c._rows.out")
            .await[0]["n"],
        0
    );
    // the row view as of the snapshot that wrote it: the filter of then on the rows of then
    let written = l.rows("SELECT max(snapshot_id) AS n FROM lake.snapshots() WHERE snapshot_id < (SELECT max(snapshot_id) FROM lake.snapshots() WHERE author = 'person:p')").await[0]["n"].as_i64().unwrap();
    assert_eq!(l.rows(&format!("SELECT count(*) FILTER (len(violations) > 0) AS n FROM c._rows.out AT (VERSION => {written})")).await[0]["n"], 1);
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
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_column_shows_every_view_above_it_as_broken_and_the_alarm_names_them() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "an output and a check on it",
        "
        CREATE SCHEMA c; CREATE SCHEMA c._checks;
        CREATE VIEW c.out AS SELECT k, v FROM s.t;
        CREATE VIEW c._checks.v_missing AS SELECT k FROM c.out WHERE v IS NULL",
    )
    .await
    .unwrap();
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
         CREATE VIEW c.filtered AS SELECT k FROM s.t WHERE v > 0;
         CREATE MACRO c.over(x) AS TABLE SELECT k FROM s.t WHERE v > x; CREATE VIEW c.through AS FROM c.over(0);
         CREATE VIEW c.above AS FROM c.two",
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
    // `other` reads s.t and a column `v`, but of s.u: it is not named. A column used only in a filter is, also in a macro;
    // `above` reads a view that is broken and names nothing that is gone
    assert_eq!(named, ["filtered", "through", "two"]);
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
    assert!(words.state_after_call.metadata_invalid.is_empty());
    let fact = l.rows("SELECT terms->'description'->>'value' AS said FROM gloss.contract('s') WHERE part = '' AND object_name = 't' AND column_name = ''").await;
    assert_eq!(fact[0]["said"], "what it is, in plain words");
    let wrong = l
        .write(
            "agent:a",
            "a misspelt property and a value of the wrong type",
            "COMMENT ON COLUMN s.t.n IS '{\"allowed_values\": 5, \"requierd\": true}'",
        )
        .await
        .unwrap();
    assert_eq!(
        wrong.state_after_call.metadata_invalid.len(),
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
    assert!(fixed.state_after_call.metadata_invalid.is_empty());
    assert_eq!(
        fixed.state_after_call.rules_violated.len(),
        1,
        "{:?}",
        fixed.state_after_call
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_filter_may_name_another_column_of_the_row() {
    let l = lake();
    l.source_of("s", "t", "full", &["k"], "k,v,w\n1,0.2,0.1\n2,0.1,0.3\n")
        .await;
    let answer = l
        .write(
            "person:p",
            "w may not be above v",
            "COMMENT ON COLUMN s.t.w IS '{\"maximum\": {\"column\": \"v\"}}'",
        )
        .await
        .unwrap();
    assert_eq!(
        answer.state_after_call.rules_violated[0]["rows"], 1,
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
        l.rows("SELECT rule FROM gloss.checks('s')").await[0]["rule"],
        "r"
    );
    assert_eq!(l.rows("SELECT terms->'description'->>'value' AS said FROM gloss.contract('s') WHERE object_name = 'y' AND column_name = ''").await[0]["said"], "d");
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
    let read = l.rows("SELECT schema_name AS in_schema, object_name AS in_object FROM gloss.upstream('c', 'o') ORDER BY distance").await;
    // the source's table, and the view that fills it
    let read: Vec<_> = read.iter().map(|r| &r["in_object"]).collect();
    assert_eq!(read, ["t", "t"]);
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
        COMMENT ON COLUMN s.t.n IS '{\"references\": {\"table\": [\"s\", \"c\"], \"column\": \"n\"}}'",
        )
        .await
        .unwrap();
    let state = &made.state_after_call;
    assert!(state.metadata_invalid.is_empty(), "{state:?}");
    // the source's rows hold a, b and c: one finds no code
    assert_eq!(state.rules_violated.len(), 1, "{state:?}");
    assert_eq!(state.rules_violated[0]["rows"], 1);
    // the other side changes: the answer of that call gives the relationship's state
    let fixed = l
        .write("agent:a", "a code more", "INSERT INTO s.c VALUES ('c')")
        .await
        .unwrap();
    assert!(
        fixed.state_after_call.rules_violated.is_empty(),
        "{:?}",
        fixed.state_after_call
    );
    // and as of the snapshot before that call, the row is still marked
    let then = fixed.snapshot_id.unwrap() - 1;
    let was = l
        .rows(&format!(
            "SELECT count(*) FILTER (len(violations) > 0) AS n FROM s._rows.t AT (VERSION => {then})"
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
    // by category: s.c has the members a (2 rows), b and z; by a period with a measure: one row per k of s.t
    let members = l
        .rows("SELECT member, rows FROM gloss.slices('s.c') ORDER BY ALL")
        .await;
    assert_eq!(members.len(), 3);
    assert_eq!(members[0]["member"], "a");
    assert_eq!(members[0]["rows"], 2);
    let by_period = l
        .rows("SELECT period, rows, total FROM gloss.slices('s.t', per := k, measure := v) WHERE column_name = 'n' ORDER BY period")
        .await;
    assert_eq!(by_period.len(), 3);
    assert_eq!(by_period[0]["period"], 1);
    assert_eq!(by_period[0]["total"], 0.2);
    // an empty value is a member
    let empty = l
        .rows("SELECT rows FROM gloss.slices('s.t') WHERE column_name = 'v' AND member IS NULL")
        .await;
    assert_eq!(empty[0]["rows"], 1);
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
    let broken = &answer.state_after_call.rules_violated;
    assert!(
        broken
            .iter()
            .any(|r| r["table"] == "c.out" && r["rule"] == "key: repeats" && r["rows"] == 3),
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
            "COMMENT ON COLUMN s.t.n IS '{\"references\": {\"table\": [\"s\", \"c\"], \"column\": \"nope\"}}'",
        )
        .await
        .unwrap();
    assert_eq!(wrong.failed_after_call.len(), 1);
    let corrected = l
        .write(
            "agent:a",
            "the reference, corrected",
            "COMMENT ON COLUMN s.t.n IS '{\"references\": {\"table\": [\"s\", \"c\"], \"column\": \"n\"}}'",
        )
        .await
        .unwrap();
    assert!(corrected.failed_after_call.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fact_on_a_column_ends_when_the_output_is_replaced_without_it() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "an output",
        "CREATE SCHEMA c;
         INSERT INTO c._gloss.schema_comment VALUES ('{\"specification\": \"p\", \"owner\": \"o\"}'); CREATE VIEW c.o AS SELECT k, n AS code, v AS draft FROM s.t;
         COMMENT ON COLUMN c.o.draft IS '{\"description\": \"a draft\"}';
         COMMENT ON COLUMN c.o.code IS '{\"description\": \"a code\"}'",
    )
    .await
    .unwrap();
    let terms = "SELECT column_name FROM gloss.contract('c') WHERE terms->'description'->>'value' IS NOT NULL ORDER BY 1";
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
async fn a_row_view_and_a_refusal_of_it_go_with_their_output() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "an output",
        "CREATE SCHEMA c; CREATE VIEW c.o AS SELECT k, n AS code FROM s.t; COMMENT ON COLUMN c.o.k IS '{\"required\": true}'",
    )
    .await
    .unwrap();
    let row_views =
        "SELECT object_name FROM gloss.objects WHERE schema_name = 'c' AND part = '_rows'";
    assert_eq!(l.rows(row_views).await[0]["object_name"], "o");
    let wrong = l
        .write(
            "agent:a",
            "a reference to nothing",
            "COMMENT ON COLUMN c.o.code IS '{\"references\": {\"table\": [\"s\", \"t\"], \"column\": \"nope\"}}'",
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
    // the output under its new name has no rule stated yet: no row view is left
    assert!(l.rows(row_views).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_view_as_long_or_as_deep_as_the_engine_takes_is_followed_without_ending_the_process() {
    let l = lake();
    l.source().await;
    let chain = vec!["SELECT k, n FROM s.t"; 1000].join(" UNION ALL ");
    // at 900 DuckLake's CREATE VIEW ends the process on macOS, whose threads the engine starts have 512 KiB of stack
    let sum = vec!["k"; 400].join(" + ");
    let nested = format!(
        "{}SELECT k FROM s.t{}",
        "SELECT * FROM (".repeat(400),
        ")".repeat(400)
    );
    l.write("agent:a", "long and deep", &format!(
        "CREATE SCHEMA c; CREATE VIEW c.chain AS {chain}; CREATE VIEW c.sum AS SELECT {sum} AS k FROM s.t; CREATE VIEW c.nested AS {nested}"
    )).await.unwrap();
    for view in ["chain", "sum", "nested"] {
        let from = l
            .rows(&format!(
                "SELECT in_object || '.' || in_column AS f FROM gloss.column_lineage('c', '{view}') WHERE basis = 'value' AND column_name = 'k'"
            ))
            .await;
        assert_eq!((from.len(), &from[0]["f"]), (1, &"t.k".into()), "{view}");
    }
    // so deep that the door does not see its query: the name without a schema is said where the view is followed
    l.write(
        "agent:a",
        "a short name",
        &format!(
            "CREATE TABLE c.u AS SELECT 1 AS k; CREATE VIEW c.short AS SELECT {sum} AS k FROM u"
        ),
    )
    .await
    .unwrap();
    let said = l
        .rows("SELECT in_column FROM gloss.column_lineage('c', 'short') WHERE basis = 'not read'")
        .await;
    assert!(
        said[0]["in_column"]
            .as_str()
            .unwrap()
            .contains("Table with name u does not exist"),
        "{said:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_columns_of_a_view_what_they_are_made_from_and_who_reads_whom_follow_each_change_of_a_definition()
 {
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
    // and so does where it comes from, and what rests on it
    let from = "SELECT coalesce(string_agg(column_name || ' from ' || in_schema || '.' || in_object || '.' || in_column, ', ' ORDER BY column_name), '') AS f FROM gloss.column_lineage('c', 'o') WHERE basis = 'value'";
    assert_eq!(
        l.rows(from).await[0]["f"],
        "k from s.t.k, n from s.t.n, v from s.t.v, w from s.t.w"
    );
    let rests = "SELECT coalesce(string_agg(object_name || '.' || column_name, ', ' ORDER BY distance), '') AS r FROM gloss.column_impact('s', 't', 'w') WHERE schema_name = 'c'";
    assert_eq!(l.rows(rests).await[0]["r"], "step.w, o.w");
    // a name the lake does not have is an error, never "nothing depends on it"
    for read in [
        "FROM gloss.column_impact('s', 't', 'no_such')",
        "FROM gloss.column_lineage('c', 'no_such')",
        "FROM gloss.downstream('s', 'no_such')",
        "FROM gloss.upstream('c', 'no_such')",
    ] {
        assert!(l.read(read).await.is_err(), "{read}");
    }
    assert!(l.rows("FROM gloss.downstream('c', 'o')").await.is_empty());
    // a replaced step reads something else: the table is no longer read, the output has the step's columns
    l.write("agent:a", "another step", "
        CREATE TABLE c.other AS SELECT 1 AS k; CREATE OR REPLACE VIEW c._build.step AS SELECT k FROM c.other").await.unwrap();
    assert_eq!(l.rows(above).await[0]["d"], "");
    assert_eq!(l.rows(columns).await[0]["c"], "[k]");
    let below = l.rows("SELECT string_agg(object_name || ' ' || distance, ', ' ORDER BY distance) AS u FROM gloss.upstream('c', 'o')").await;
    assert_eq!(below[0]["u"], "step 1, other 2");
    assert_eq!(l.rows(from).await[0]["f"], "k from c.other.k");
    assert_eq!(l.rows(rests).await[0]["r"], "");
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
async fn a_check_runs_when_rows_below_it_changed_and_not_for_a_fact_or_an_unchanged_delivery() {
    let l = lake();
    l.source().await;
    l.load("k,n,v\n1,a,0.2\n2,b,\n").await;
    let made = l
        .write(
            "agent:a",
            "an output and a check on it",
            "
        CREATE SCHEMA c; CREATE SCHEMA c._checks; CREATE VIEW c.o AS SELECT k, v FROM s.t;
        CREATE VIEW c._checks.v_missing AS SELECT k FROM c.o WHERE v IS NULL",
        )
        .await
        .unwrap();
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
        state.checks.is_empty() && state.tables.is_empty() && state.rules_violated.is_empty(),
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
    // a delivery that changed no row changed nothing a check reads: none is run
    let same = l.load("k,n,v\n1,a,0.2\n2,b,\n3,c,\n").await;
    assert!(
        same.state_after_call.checks.is_empty(),
        "{:?}",
        same.state_after_call
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replaced_output_answers_with_its_broken_filters_and_the_checks_that_read_it() {
    let l = lake();
    l.source().await;
    l.load("k,n,v\n1,a,0.2\n2,b,\n").await;
    l.write(
        "agent:a",
        "an output with a filter and a check",
        "
        CREATE SCHEMA c; CREATE SCHEMA c._checks; CREATE VIEW c.o AS SELECT k, v FROM s.t;
        COMMENT ON COLUMN c.o.v IS '{\"required\": true}';
        CREATE VIEW c._checks.v_missing AS SELECT k FROM c.o WHERE v IS NULL",
    )
    .await
    .unwrap();
    // the same rows under a new definition: what was broken is still said
    let same = l
        .write(
            "agent:a",
            "one more column",
            "CREATE OR REPLACE VIEW c.o AS SELECT k, v, n FROM s.t",
        )
        .await
        .unwrap();
    let state = &same.state_after_call;
    assert_eq!(
        number(&state.rules_violated, "table", "o", "rows"),
        Some(1),
        "{state:?}"
    );
    assert_eq!(
        number(&state.checks, "check", "v_missing", "rows_found"),
        Some(1),
        "{state:?}"
    );
    // other rows under a new definition: the check finds none
    let fewer = l
        .write(
            "agent:a",
            "without the empty ones",
            "CREATE OR REPLACE VIEW c.o AS SELECT k, v, n FROM s.t WHERE v IS NOT NULL",
        )
        .await
        .unwrap();
    let state = &fewer.state_after_call;
    assert!(state.rules_violated.is_empty(), "{state:?}");
    assert_eq!(
        number(&state.checks, "check", "v_missing", "rows_found"),
        Some(0),
        "{state:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_load_answers_with_each_output_above_its_tables_and_with_the_error_of_one_it_can_no_longer_read()
 {
    let l = lake();
    l.source().await;
    l.load("k,n,v\n1,a,0.2\n").await;
    // made on rows it can compute: making it reads no row
    let made = l
        .write(
            "agent:a",
            "an output that reads a text as a number",
            "
        CREATE SCHEMA c; CREATE VIEW c.o AS SELECT k, CAST(replace(n, 'a', '1') AS INTEGER) AS m FROM s.t",
        )
        .await
        .unwrap();
    assert!(
        made.state_after_call.tables.is_empty(),
        "{:?}",
        made.state_after_call
    );
    let fine = l.load("k,n,v\n1,a,0.2\n2,a,0.1\n").await;
    assert_eq!(
        number(&fine.state_after_call.tables, "table", "c.o", "rows"),
        Some(2),
        "{:?}",
        fine.state_after_call
    );
    // a delivery with a value the output cannot compute: the engine still accepts the view, the answer says it
    let broke = l.load("k,n,v\n1,a,0.2\n2,b,0.1\n").await;
    let state = &broke.state_after_call;
    let output = state.tables.iter().find(|t| t["table"] == "c.o").unwrap();
    assert!(
        output["error"].is_string() && state.views_broken.is_empty(),
        "{state:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_stated_is_read_where_the_catalogs_clock_is_ahead_of_the_servers() {
    let l = lake();
    l.write("agent:a", "a schema", "CREATE SCHEMA s")
        .await
        .unwrap();
    for said in ["first", "second"] {
        l.write(
            "agent:a",
            "what it is",
            &format!(
                "INSERT INTO s._gloss.schema_comment VALUES ('{{\"description\": \"{said}\"}}')"
            ),
        )
        .await
        .unwrap();
    }
    l.write("agent:a", "the catalog's clock is ahead", "UPDATE __ducklake_metadata_lake.ducklake_snapshot
        SET snapshot_time = snapshot_time + INTERVAL 60 SECOND WHERE snapshot_id = (SELECT max(snapshot_id) FROM __ducklake_metadata_lake.ducklake_snapshot)")
        .await
        .unwrap();
    let rows = l
        .rows("SELECT terms->'description'->>'value' AS said FROM gloss.contract('s') WHERE terms->'description'->>'value' IS NOT NULL")
        .await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["said"], "second");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_through_a_macro_follows_the_table_and_the_macro() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "a check through two macros",
        "
        CREATE SCHEMA c; CREATE SCHEMA c._checks;
        CREATE MACRO c.inner_rows() AS TABLE SELECT k, v FROM s.t;
        CREATE MACRO c.found() AS TABLE SELECT k FROM c.inner_rows() WHERE v IS NULL;
        CREATE VIEW c._checks.v_missing AS SELECT k FROM c.found()",
    )
    .await
    .unwrap();
    for change in [
        "UPDATE s.t SET v = NULL",
        "CREATE OR REPLACE MACRO c.inner_rows() AS TABLE SELECT k, v FROM s.t WHERE k IS NOT NULL",
    ] {
        let state = l
            .write("agent:a", "a change", change)
            .await
            .unwrap()
            .state_after_call;
        assert_eq!(state.checks.len(), 1, "{change}");
    }
    let state = l
        .write("agent:a", "gone", "DROP MACRO TABLE c.inner_rows")
        .await
        .unwrap()
        .state_after_call;
    assert_eq!(state.views_broken[0]["view"], "c._checks.v_missing");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_table_that_reads_another_through_a_macro_is_filled_after_it() {
    let l = lake();
    l.source().await;
    // the reader comes first by name, and the macro has the name of the table it feeds
    l.write(
        "agent:a",
        "two tables, one from the other",
        "
        CREATE SCHEMA c; CREATE SCHEMA c._build; CREATE VIEW c._build.z AS SELECT k FROM s.t;
        COMMENT ON VIEW c._build.z IS '{\"table\": [\"c\", \"z\"], \"key\": [\"k\"]}'",
    )
    .await
    .unwrap();
    l.write("agent:a", "the other", "
        CREATE MACRO c.a() AS TABLE SELECT k FROM c.z; CREATE VIEW c._build.a AS SELECT k FROM c.a();
        COMMENT ON VIEW c._build.a IS '{\"table\": [\"c\", \"a\"], \"key\": [\"k\"]}'").await.unwrap();
    l.write(
        "agent:a",
        "a row less",
        "DELETE FROM s.t WHERE k = (SELECT min(k) FROM s.t)",
    )
    .await
    .unwrap();
    let left = l.rows("SELECT (SELECT count(*) FROM s.t) AS t, (SELECT count(*) FROM c.z) AS z, (SELECT count(*) FROM c.a) AS a").await;
    assert!(
        left[0]["t"] == left[0]["z"] && left[0]["t"] == left[0]["a"],
        "{left:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_schema_shows_the_views_of_others_above_it_as_broken() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "views on a source, one of its parts and an output",
        "CREATE SCHEMA c; CREATE VIEW c.above AS SELECT k FROM S.T; CREATE VIEW c.further AS FROM c.above;
         CREATE VIEW s._build.step AS SELECT 1 AS one; CREATE VIEW c.step AS FROM s._build.step;
         CREATE VIEW c.alone AS SELECT 1 AS one",
    )
    .await
    .unwrap();
    for (dropped, above) in [
        ("s._build", vec!["c.step"]),
        ("s", vec!["c.above", "c.further"]),
    ] {
        let statement = format!("DROP SCHEMA {dropped} CASCADE");
        let said = l.write("agent:a", "gone", &statement).await.unwrap();
        let broken = said.state_after_call.views_broken;
        let broken: Vec<_> = broken.iter().map(|v| &v["view"]).collect();
        assert_eq!(broken, above);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thing_in_the_graph_is_a_name_and_its_kind() {
    let l = lake();
    // one name three times, each read by a view
    l.write("agent:a", "names", "
        CREATE SCHEMA b; CREATE TABLE b.t AS SELECT 4 AS k; CREATE MACRO b.t() AS 1; CREATE MACRO b.t() AS TABLE SELECT 3 AS k;
        CREATE VIEW b.of_value AS SELECT b.t() AS x; CREATE VIEW b.of_macro AS SELECT k FROM b.t(); CREATE VIEW b.of_table AS SELECT k FROM b.t").await.unwrap();
    for (kind, above) in [
        ("scalar macro", "of_value"),
        ("table macro", "of_macro"),
        ("table", "of_table"),
    ] {
        let found = l
            .rows(&format!(
                "FROM gloss.downstream('b', 't', of_kind := '{kind}')"
            ))
            .await;
        assert_eq!(
            (found.len(), &found[0]["object_name"]),
            (1, &above.into()),
            "{kind}"
        );
    }
    // a name that went is still named, without a kind, and is the same thing when it is there again
    let named =
        "SELECT object_name, kind FROM gloss.upstream('b', 'of_macro') WHERE object_name = 't'";
    l.write("agent:a", "gone", "DROP MACRO TABLE b.t")
        .await
        .unwrap();
    assert_eq!(l.rows(named).await[0]["kind"], serde_json::Value::Null);
    l.write(
        "agent:a",
        "again",
        "CREATE MACRO b.t() AS TABLE SELECT 5 AS k",
    )
    .await
    .unwrap();
    assert_eq!(l.rows(named).await[0]["kind"], "table macro");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_view_or_macro_names_everything_of_the_lake_with_its_schema() {
    let l = lake();
    l.write(
        "agent:a",
        "names",
        "
        CREATE SCHEMA c; CREATE TABLE c.t AS SELECT 'a' AS k; CREATE MACRO c.f(x) AS x || '!'",
    )
    .await
    .unwrap();
    for refused in [
        "CREATE VIEW c.v AS SELECT k FROM t",
        "CREATE VIEW c.v AS SELECT f(k) AS k FROM c.t",
        "CREATE VIEW c.v AS SELECT k.f() AS k FROM c.t",
        "CREATE MACRO c.g() AS TABLE SELECT k FROM t",
        "CREATE MACRO c.g(x) AS f(x)",
        // the views beside it that call the engine's function would call the macro
        "CREATE MACRO c.upper(x) AS x",
    ] {
        let said = l
            .write("agent:a", "a name", &format!("SELECT 1; {refused}"))
            .await
            .unwrap_err();
        assert_eq!(
            (said.code, said.statement),
            (Code::Statement, Some(2)),
            "{refused}"
        );
    }
    assert_eq!(
        l.rows("FROM gloss.objects WHERE (schema_name, part) = ('c', '')")
            .await
            .len(),
        2
    );
    // names the query gives itself and the engine's functions are no names of the lake
    l.write(
        "agent:a",
        "full names",
        "CREATE VIEW c.v AS WITH t AS (SELECT k FROM c.t) SELECT c.f(k.upper()) AS k FROM t",
    )
    .await
    .unwrap();
    let read = l
        .rows("SELECT object_name FROM gloss.upstream('c', 'v') ORDER BY ALL")
        .await;
    let read: Vec<_> = read.iter().map(|r| &r["object_name"]).collect();
    assert_eq!(read, ["f", "t"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_view_is_not_replaced_by_one_that_reads_itself() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "two views",
        "CREATE SCHEMA c; CREATE VIEW c.a AS SELECT k FROM s.t; CREATE VIEW c.b AS SELECT k FROM c.a",
    )
    .await
    .unwrap();
    let before = l.rows("FROM c.b").await;
    for circle in ["c.a", "c.b"] {
        let replace = format!("CREATE OR REPLACE VIEW c.a AS SELECT k FROM {circle}");
        let said = l.write("agent:a", "a circle", &replace).await.unwrap_err();
        assert_eq!(said.code, Code::Statement, "{circle}");
    }
    assert_eq!(l.rows("FROM c.b").await, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_table_asked_for_in_another_case_is_filled_again() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "a table",
        "
        CREATE SCHEMA c; CREATE SCHEMA c._build; CREATE VIEW c._build.f AS SELECT k FROM s.t;
        COMMENT ON VIEW c._build.f IS '{\"table\": [\"C\", \"F\"], \"key\": [\"k\"]}'",
    )
    .await
    .unwrap();
    let said = l
        .write("agent:a", "fewer rows", "DELETE FROM s.t")
        .await
        .unwrap();
    assert!(
        said.failed_after_call.is_empty(),
        "{:?}",
        said.failed_after_call
    );
    assert_eq!(l.rows("SELECT count(*) AS n FROM c.f").await[0]["n"], 0);
}

/// The terms of a contract, one row each: `term` is `place.property`, `says` the value as text, with the basis and
/// the question that names the term.
async fn terms(l: &common::Scratch, schema: &str, which: &str) -> Vec<Row> {
    l.rows(&format!(
        "SELECT concat_ws('.', nullif(c.part, ''), c.object_name, c.column_name, t.key) AS term, t.value->>'value' AS says, \
                t.value->>'basis' AS basis, t.value->>'question_id' AS question_id, t.value->>'accepted_by' AS accepted_by \
         FROM gloss.contract('{schema}') c, json_each(c.terms) t WHERE {which}"
    ))
    .await
}

fn named<'a>(rows: &'a [Row], term: &str) -> &'a Row {
    rows.iter()
        .find(|r| r["term"] == term)
        .unwrap_or_else(|| panic!("{term} in {rows:?}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contract_lists_what_is_stated_the_type_of_each_column_and_what_nobody_stated() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "an output",
        "CREATE SCHEMA c;
         INSERT INTO c._gloss.schema_comment VALUES ('{\"owner\": \"o\"}'); CREATE VIEW c.o AS SELECT k, v FROM s.t;
         COMMENT ON VIEW c.o IS '{\"grain\": \"one row per k\", \"role\": \"fact\"}';
         COMMENT ON COLUMN c.o.k IS '{\"role\": \"key\"}';
         COMMENT ON COLUMN c.o.v IS '{\"role\": \"measure\", \"unit\": \"u\"}'",
    )
    .await
    .unwrap();
    // the terms of the contract itself, of the view and of its columns
    let all = terms(&l, "c", "true").await;
    let mut stated: Vec<&str> = all.iter().map(|r| r["term"].as_str().unwrap()).collect();
    stated.sort_unstable();
    assert_eq!(
        stated,
        [
            "..owner",
            "..specification",
            "..status",
            "..upstream",
            "o..fact_type",
            "o..grain",
            "o..key",
            "o..role",
            "o.k.derivation",
            "o.k.description",
            "o.k.role",
            "o.v.additivity",
            "o.v.derivation",
            "o.v.description",
            "o.v.role",
            "o.v.unit"
        ]
    );
    // stated, with its basis; the engine's type on the row of the column; and without a value what nobody stated:
    // what was asked for, a key
    assert_eq!(named(&all, "o.v.unit")["says"], "u");
    assert_eq!(named(&all, "o.v.unit")["basis"], "assumed");
    let columns = l
        .rows("SELECT column_name, type FROM gloss.contract('c') WHERE object_name = 'o'")
        .await;
    // the row of the view first, then its columns in their order
    let types: Vec<(&str, Option<&str>)> = columns
        .iter()
        .map(|r| (r["column_name"].as_str().unwrap(), r["type"].as_str()))
        .collect();
    assert_eq!(types[0], ("", None));
    assert_eq!(types[1].0, "k");
    assert_eq!(types[2], ("v", Some("double")));
    for nobody in [
        "..specification",
        "o..key",
        "o..fact_type",
        "o.v.additivity",
    ] {
        assert!(named(&all, nobody)["says"].is_null(), "{nobody}: {all:?}");
    }
    // the output names the schema it reads
    assert_eq!(named(&all, "..upstream")["says"], "[\"s\"]");
    // a source: nobody asked for it; its table's key is the one its build view states, and watched there
    let source = terms(&l, "s", "t.value->>'value' IS NULL OR t.key = 'key'").await;
    let mut open: Vec<&str> = source.iter().map(|r| r["term"].as_str().unwrap()).collect();
    open.sort_unstable();
    assert_eq!(open, ["_build.t..key", "t..grain", "t..role"]);
    assert_eq!(named(&source, "_build.t..key")["basis"], "measured");
    // nothing is stated on its columns: they are on the row of the table and have no row of their own
    let rows = l
        .rows("SELECT column_name, columns_not_stated FROM gloss.contract('s') WHERE object_name = 't' AND part = ''")
        .await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(
        rows[0]["columns_not_stated"],
        serde_json::json!({"k": "int64", "n": "varchar", "v": "float64"})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_result_of_a_write_names_what_the_contract_of_a_defined_view_does_not_state() {
    let l = lake();
    l.source().await;
    let made = l
        .write(
            "agent:a",
            "an output",
            "CREATE SCHEMA c; CREATE VIEW c.o AS SELECT k, n FROM s.t",
        )
        .await
        .unwrap();
    // the view itself, then its columns, those with the same terms together: a number has no role yet
    let open: Vec<_> = (made.state_after_call.not_stated.iter())
        .map(|r| serde_json::to_value(r).unwrap())
        .collect();
    assert_eq!(
        open,
        [
            serde_json::json!({"object": "c.o", "terms": ["grain", "key", "role"]}),
            serde_json::json!({"object": "c.o", "columns": ["k"], "terms": ["derivation", "description", "role"]}),
            serde_json::json!({"object": "c.o", "columns": ["n"], "terms": ["derivation", "description"]}),
        ]
    );
    let stated = l
        .write(
            "agent:a",
            "the terms of the view and of one column",
            r#"COMMENT ON VIEW c.o IS '{"grain": "one k", "key": ["k"], "role": "dimension"}';
               COMMENT ON COLUMN c.o.k IS '{"description": "d", "derivation": "as delivered", "role": "key"}'"#,
        )
        .await
        .unwrap();
    let open = &stated.state_after_call.not_stated;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(open[0]["columns"], serde_json::json!(["n"]));
    // rows that change define nothing
    let rows = l
        .write("agent:a", "a row", "INSERT INTO s.t VALUES (9, 'z', 0.9)")
        .await
        .unwrap();
    assert!(rows.state_after_call.not_stated.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_decides_the_term_its_question_names_and_no_other() {
    let l = lake();
    l.source().await;
    let asked = l.write(
        "agent:a",
        "an output, a look at it, and questions about a term, a column and a term nobody stated",
        "CREATE SCHEMA c; CREATE VIEW c.o AS SELECT k, n, v FROM s.t;
         COMMENT ON VIEW c.o IS '{\"grain\": \"one k\", \"role\": \"fact\"}';
         COMMENT ON COLUMN c.o.n IS '{\"description\": \"d\", \"unit\": \"u\"}';
         COMMENT ON COLUMN c.o.k IS '{\"description\": \"d\"}';
         COMMENT ON COLUMN c.o.v IS '{\"role\": \"measure\", \"unit\": \"u\"}';
         INSERT INTO c._gloss.question (question_id, subjects, question, proposal) VALUES ('look', [['c', 'o'], ['c', 'o', 'n'], ['c', 'o', 'n', 'description']], 'the output?', 'c.o');
         INSERT INTO c._gloss.question (question_id, subjects, question) VALUES
           ('unit', [['c', 'o', 'n', 'unit']], 'which unit?'), ('grain', [['c', 'o', '', 'grain']], 'what is a row?'),
           ('column', [['c', 'o', 'k']], 'what is k?'), ('unknown', [['c', 'o', '', 'role']], 'a fact?'),
           ('sums', [['c', 'o', 'v', 'additivity']], 'may v be summed?'), ('nowhere', [['c', 'gone', 'x', 'unit']], 'which?'),
           ('no word', [['c', 'o', 'grain']], 'what is a row?')",
    )
    .await
    .unwrap();
    // a subject that names nothing that is there, or the view's term without '' for the column: the call says so
    let unknown: Vec<&str> = asked
        .state_after_call
        .metadata_invalid
        .iter()
        .map(|r| r["problem"].as_str().unwrap().split(':').next().unwrap())
        .collect();
    assert_eq!(unknown, ["no word", "nowhere"]);
    l.write(
        "person:p",
        "answered",
        "INSERT INTO c._gloss.decision (question_id, answer, note) VALUES ('look', 'confirmed', NULL), ('unit', 'u', 'always'),
           ('grain', 'one k', NULL), ('column', 'a number', NULL), ('unknown', 'unknown', NULL)",
    )
    .await
    .unwrap();
    let all = terms(&l, "c", "true").await;
    // the term a question names, on a column and on the view
    assert_eq!(named(&all, "o.n.unit")["basis"], "decided");
    assert_eq!(named(&all, "o.n.unit")["question_id"], "unit");
    assert_eq!(named(&all, "o..grain")["basis"], "decided");
    // not the term beside it in the same comment, not through a question about the column, not through a look
    // at the output, not where the person did not know
    for assumed in ["o.n.description", "o.k.description", "o..role", "o.v.unit"] {
        assert_eq!(
            named(&all, assumed)["basis"],
            "assumed",
            "{assumed}: {all:?}"
        );
    }
    // a term nobody stated shows the question that asks it
    assert!(named(&all, "o.v.additivity")["says"].is_null());
    assert_eq!(named(&all, "o.v.additivity")["question_id"], "sums");
    // the row of each thing a question names refers to the question: its id, the term it names, who asked and
    // who answered. One that names nothing that exists is on the row of the schema. The text and the answer are
    // in gloss.questions.
    let asked = l
        .rows(
            "SELECT q.value->>'question_id' AS question_id, concat_ws('.', c.object_name, c.column_name) AS place, \
                    coalesce(q.value->>'property', '') AS property, json_keys(q.value) AS keys, \
                    q.value->>'asked_by' AS asked_by, q.value->>'answered_by' AS answered_by \
             FROM gloss.contract('c') c, json_each(c.questions) q ORDER BY question_id, place, property",
        )
        .await;
    let at: Vec<(&str, &str, &str)> = asked
        .iter()
        .map(|r| {
            (
                r["question_id"].as_str().unwrap(),
                r["place"].as_str().unwrap(),
                r["property"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        at,
        [
            ("column", "o.k", ""),
            ("grain", "o.", "grain"),
            ("look", "o.", ""),
            ("look", "o.n", ""),
            ("look", "o.n", "description"),
            ("no word", ".", ""),
            ("nowhere", ".", ""),
            ("sums", "o.v", "additivity"),
            ("unit", "o.n", "unit"),
            ("unknown", "o.", "role")
        ]
    );
    let unit = asked.iter().find(|r| r["question_id"] == "unit").unwrap();
    assert_eq!(unit["answered_by"], "person:p");
    let open = asked.iter().find(|r| r["question_id"] == "sums").unwrap();
    assert!(open["answered_by"].is_null());
    assert_eq!(open["asked_by"], "agent:a");
    assert_eq!(
        open["keys"],
        serde_json::json!(["question_id", "property", "asked_by"])
    );
    // a term that is asked again is open again, and shows the question that asks it
    l.write(
        "agent:a",
        "the data changed",
        "INSERT INTO c._gloss.question (question_id, subjects, question) VALUES ('grain again', [['c', 'o', '', 'grain']], 'still one k?')",
    )
    .await
    .unwrap();
    let again = terms(&l, "c", "t.key = 'grain'").await;
    assert_eq!(again[0]["basis"], "assumed");
    assert_eq!(again[0]["question_id"], "grain again");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contract_is_active_by_its_owners_word_and_shows_what_was_stated_since() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "a contract, and its agent calls it active",
        "CREATE SCHEMA c; CREATE VIEW c.o AS SELECT k, v FROM s.t;
         INSERT INTO c._gloss.schema_comment VALUES ('{\"specification\": \"p\", \"owner\": \"o\", \"status\": \"active\"}')",
    )
    .await
    .unwrap();
    let status = "t.key = 'status'";
    let since = "SELECT object_name, column_name FROM gloss.contract('c') WHERE changed_since";
    // an agent's word accepts nothing
    let now = terms(&l, "c", status).await;
    assert_eq!(now.len(), 1);
    assert_eq!(now[0]["says"], "draft");
    assert!(now[0]["basis"].is_null());
    l.write(
        "person:o",
        "accepted",
        "INSERT INTO c._gloss.schema_comment VALUES ('{\"specification\": \"p\", \"owner\": \"o\", \"status\": \"active\"}')",
    )
    .await
    .unwrap();
    let now = terms(&l, "c", status).await;
    assert_eq!(now[0]["says"], "active");
    assert_eq!(now[0]["basis"], "decided");
    assert_eq!(now[0]["accepted_by"], "person:o");
    // a delivery changes rows, not the contract
    l.load("k,n,v\n1,a,0.2\n7,x,0.7\n").await;
    assert!(l.rows(since).await.is_empty());
    // a term stated after: still active, and the owner sees which one is new
    l.write(
        "agent:a",
        "a term",
        "COMMENT ON COLUMN c.o.v IS '{\"unit\": \"u\"}'",
    )
    .await
    .unwrap();
    let new = l.rows(since).await;
    assert_eq!(new.len(), 1);
    assert_eq!(new[0]["column_name"], "v");
    assert_eq!(terms(&l, "c", status).await[0]["says"], "active");
    // the status withdrawn on the schema: a draft again, and an agent that says active does not bring the owner's word back
    for said in [
        "{\"owner\": \"o\"}",
        "{\"owner\": \"o\", \"status\": \"active\"}",
    ] {
        l.write(
            "agent:a",
            "reworked",
            &format!("INSERT INTO c._gloss.schema_comment VALUES ('{said}')"),
        )
        .await
        .unwrap();
        let now = terms(&l, "c", status).await;
        assert_eq!(now[0]["says"], "draft", "{said}");
        assert!(now[0]["accepted_by"].is_null());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_result_of_a_check_is_read_at_the_current_snapshot_and_with_the_contract() {
    let mut l = lake();
    l.source().await;
    let checks = "SELECT rows_found, error, snapshot_id FROM gloss.checks('s')";
    let made = l
        .write(
            "agent:a",
            "a check",
            "CREATE VIEW s._checks.v_missing AS SELECT k FROM s.t WHERE v IS NULL",
        )
        .await
        .unwrap();
    // created: the result is of the snapshot that is read. The lake has no snapshot for it.
    let first = l.rows(checks).await;
    assert_eq!(first[0]["rows_found"], 1);
    assert_eq!(first[0]["snapshot_id"], made.snapshot_id.unwrap());
    let newest = l
        .rows("SELECT max(snapshot_id) AS n FROM lake.snapshots()")
        .await;
    assert_eq!(newest[0]["n"], made.snapshot_id.unwrap());
    // a load changes the rows the check reads
    l.load("k,n,v\n1,a,\n2,b,\n3,c,0.1\n").await;
    let loaded = l.rows(checks).await;
    assert_eq!(loaded[0]["rows_found"], 2);
    // the contract returns the result on the row of the check
    let contract = l
        .rows("SELECT result->>'rows_found' AS rows_found, result->>'snapshot_id' AS snapshot_id FROM gloss.contract('s') WHERE part = '_checks'")
        .await;
    assert_eq!(contract.len(), 1);
    assert_eq!(contract[0]["rows_found"], "2");
    assert_eq!(
        contract[0]["snapshot_id"],
        loaded[0]["snapshot_id"].to_string()
    );
    // metadata on the table: the call runs no check, and the result is of the new snapshot
    let said = l
        .write(
            "agent:a",
            "what it is",
            "COMMENT ON TABLE s.t IS '{\"description\": \"d\"}'",
        )
        .await
        .unwrap();
    assert!(said.state_after_call.checks.is_empty());
    let after = l.rows(checks).await;
    assert_eq!(after[0]["rows_found"], 2);
    assert_eq!(after[0]["snapshot_id"], said.snapshot_id.unwrap());
    // the lake is opened again: the result is there
    let start = glossdb_engine::start::workspace(l.dir.path());
    drop(l.lake);
    l.lake = glossdb_core::Lake::open(&start, common::limits(120)).unwrap();
    assert_eq!(l.rows(checks).await[0]["rows_found"], 2);
    // a dropped check has no result
    l.write("agent:a", "not needed", "DROP VIEW s._checks.v_missing")
        .await
        .unwrap();
    assert!(
        l.rows("FROM gloss.contract('s') WHERE part = '_checks'")
            .await
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_the_engine_rejected_has_a_result_again_when_a_definition_below_it_is_repaired() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "a check",
        "CREATE VIEW s._checks.n_missing AS SELECT k FROM s.t WHERE n IS NULL",
    )
    .await
    .unwrap();
    let checks = "SELECT rows_found, error FROM gloss.checks('s')";
    // a renamed column breaks the check: the engine's error is its result
    l.write("agent:a", "renamed", "ALTER TABLE s.t RENAME COLUMN n TO m")
        .await
        .unwrap();
    let broken = l.rows(checks).await;
    assert!(
        broken[0]["rows_found"].is_null() && broken[0]["error"].is_string(),
        "{broken:?}"
    );
    // the name restored: no row changed and the check was not replaced
    l.write(
        "agent:a",
        "renamed back",
        "ALTER TABLE s.t RENAME COLUMN m TO n",
    )
    .await
    .unwrap();
    let repaired = l.rows(checks).await;
    assert!(repaired[0]["error"].is_null(), "{repaired:?}");
    assert_eq!(repaired[0]["rows_found"], 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_on_a_table_replaced_by_an_empty_one_finds_no_row() {
    let l = lake();
    l.write(
        "agent:a",
        "a table and a check",
        "CREATE SCHEMA s; CREATE SCHEMA s._checks; CREATE TABLE s.t(i INT); INSERT INTO s.t VALUES (1);
         CREATE VIEW s._checks.bad AS SELECT * FROM s.t WHERE i > 0",
    )
    .await
    .unwrap();
    let found = "SELECT rows_found FROM gloss.checks('s')";
    assert_eq!(l.rows(found).await[0]["rows_found"], 1);
    l.write("agent:a", "replaced", "CREATE OR REPLACE TABLE s.t(i INT)")
        .await
        .unwrap();
    assert_eq!(l.rows(found).await[0]["rows_found"], 0);
    // a check that is dropped leaves no result
    l.write("agent:a", "dropped", "DROP VIEW s._checks.bad")
        .await
        .unwrap();
    assert!(l.rows("FROM gloss.checks('s')").await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_that_names_its_table_in_a_text_or_reads_metadata_is_current() {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "a check through query_table and one on the questions",
        "CREATE VIEW s._checks.any_row AS FROM query_table('s.t');
         CREATE VIEW s._checks.asked AS FROM s._gloss.question",
    )
    .await
    .unwrap();
    let found = "SELECT object_name, rows_found, error FROM gloss.checks('s') ORDER BY object_name";
    let before = l.rows(found).await;
    assert_eq!(before[0]["rows_found"], 3, "{before:?}");
    assert_eq!(before[1]["rows_found"], 0, "{before:?}");
    l.write(
        "agent:a",
        "a row and a question",
        r#"INSERT INTO s.t VALUES (4, 'd', 0.4);
           INSERT INTO s._gloss.question (question_id, subjects, question) VALUES ('q', '[["s", "t"]]', 'What is one row?')"#,
    )
    .await
    .unwrap();
    let after = l.rows(found).await;
    assert_eq!(after[0]["rows_found"], 4, "{after:?}");
    assert_eq!(after[1]["rows_found"], 1, "{after:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_on_the_contract_or_the_catalog_has_a_result_and_one_on_the_results_of_checks_an_error()
 {
    let l = lake();
    l.source().await;
    l.write(
        "agent:a",
        "checks on the contract, on the catalog and on the checks",
        "CREATE VIEW s._checks.a_stated AS FROM gloss.contract('s') WHERE part = '' AND column_name <> '';
         CREATE VIEW s._checks.b_columns AS FROM information_schema.columns WHERE table_catalog = 'lake' AND table_schema = 's' AND table_name = 't';
         CREATE VIEW s._checks.c_failing AS FROM gloss.checks('s') WHERE rows_found > 0",
    )
    .await
    .unwrap();
    let found = l
        .rows("SELECT object_name, rows_found, error FROM gloss.checks('s') ORDER BY object_name")
        .await;
    assert!(found[0]["rows_found"].is_number(), "{found:?}");
    assert_eq!(found[1]["rows_found"], 3, "{found:?}");
    // it would ask for its own result
    assert!(found[2]["rows_found"].is_null(), "{found:?}");
    assert!(found[2]["error"].is_string(), "{found:?}");
    // what the checks read is no schema of the lake above this one
    let upstream = terms(&l, "s", "t.key = 'upstream'").await;
    assert!(upstream.is_empty(), "{upstream:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_stated_as_text_keeps_the_contract_readable() {
    let l = lake();
    let answer = l
        .write(
            "agent:a",
            "a key that is no list",
            r#"CREATE SCHEMA s; CREATE TABLE s.t(i INT); COMMENT ON TABLE s.t IS '{"key": "i"}'"#,
        )
        .await
        .unwrap();
    assert_eq!(answer.state_after_call.metadata_invalid.len(), 1);
    let key = terms(&l, "s", "t.key = 'key'").await;
    assert_eq!(key.len(), 1, "{key:?}");
    assert_eq!(key[0]["says"], "i");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_newest_answer_to_a_question_is_one_row() {
    let l = lake();
    l.write(
        "agent:a",
        "a question",
        "CREATE SCHEMA s; CREATE TABLE s.t(i INT);
         INSERT INTO s._gloss.question (question_id, subjects, question) VALUES ('q', [['s', 't', 'i', 'unit']], 'unit?')",
    )
    .await
    .unwrap();
    for (reason, answer) in [
        ("an answer", r#"('q', 'answered', 'old', '{"unit": "m"}')"#),
        ("a correction", "('q', 'unknown', NULL, NULL)"),
    ] {
        l.write(
            "person:p",
            reason,
            &format!("INSERT INTO s._gloss.decision VALUES {answer}"),
        )
        .await
        .unwrap();
    }
    let q = l.rows("FROM gloss.questions('s')").await;
    assert_eq!(q[0]["answer"], "unknown");
    assert!(q[0]["note"].is_null() && q[0]["value"].is_null(), "{q:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_on_a_column_of_a_build_view_is_not_measured() {
    let l = lake();
    l.write(
        "agent:a",
        "a rule where no row view is written",
        r#"CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE VIEW s._build.v AS SELECT 1 AS i;
           COMMENT ON COLUMN s._build.v.i IS '{"minimum": 5}'"#,
    )
    .await
    .unwrap();
    let rule = terms(&l, "s", "c.part = '_build' AND t.key = 'minimum'").await;
    assert_eq!(rule[0]["basis"], "assumed");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_created_after_acceptance_is_a_change() {
    let l = lake();
    l.write(
        "person:p",
        "accepted",
        r#"CREATE SCHEMA s; CREATE SCHEMA s._checks; CREATE TABLE s.t(i INT);
           INSERT INTO s._gloss.schema_comment VALUES ('{"owner": "p", "status": "active"}')"#,
    )
    .await
    .unwrap();
    l.write(
        "agent:a",
        "a check",
        "CREATE VIEW s._checks.bad AS SELECT i FROM s.t WHERE i > 0",
    )
    .await
    .unwrap();
    let rows = l
        .rows("SELECT changed_since FROM gloss.contract('s') WHERE part = '_checks'")
        .await;
    assert_eq!(rows[0]["changed_since"], true);
}
