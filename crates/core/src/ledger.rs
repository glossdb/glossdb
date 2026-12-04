//! The ledger: the schema `gloss` of the lake, with the tables the
//! server and its callers write, and the reads built on them.
//!
//! Every row carries the snapshot that wrote it without a column for it:
//! the lake adds `snapshot_id` to every row of every table. A row of a
//! transaction that is still open has none yet, so a read that wants the
//! newest row orders `snapshot_id DESC NULLS FIRST`. A measurement and a
//! check's result are stored after the write they describe, in a
//! snapshot of their own: their `snapshot_id` is a column, and it names
//! the snapshot of the write.

use glossdb_engine::{EngineError, LAKE, Session};
use glossdb_plan::{FactTable, Name};

/// The engine's own list of types: for the id a column's type has, the
/// type without its parameters and the engine's category for it.
pub const TYPES: &str = "SELECT type_oid, any_value(logical_type) AS base_type, \
     any_value(type_category) AS type_category FROM duckdb_types() GROUP BY type_oid";

/// The schema of the ledger.
pub const LEDGER: &str = "gloss";

/// The key of a comment that says why its facts are so. It is no
/// property: it goes with each fact into the ledger.
pub const REASON: &str = "reason";
/// The key of a comment that names the decision of a person its facts
/// rest on. No property either: a fact that rests on a decision counts
/// as a person's.
pub const DECISION: &str = "decision";

/// The properties the server itself reads.
pub const CHECK: &str = "check";
pub const MEASURE: &str = "measure";
pub const KEY: &str = "key";
pub const TABLE: &str = "table";
pub const LOAD: &str = "load";

/// How a column of a row a caller writes names what it is about.
pub enum Named {
    /// One subject.
    One,
    /// A list of subjects.
    Many,
    /// Columns of the table the row's column at this place names.
    ColumnsOf(usize),
}

/// The columns of the tables a caller writes that name a subject.
pub const NAMED: &[(&str, &[(&str, Named)])] = &[
    (
        "relationship",
        &[
            ("from_table", Named::One),
            ("from_columns", Named::ColumnsOf(0)),
            ("to_table", Named::One),
            ("to_columns", Named::ColumnsOf(2)),
        ],
    ),
    (
        "question",
        &[("subjects", Named::Many), ("proposal", Named::One)],
    ),
    ("approval", &[("subject", Named::One)]),
    ("load", &[("query", Named::One)]),
];

/// The tables a caller writes and the server stamps with who and when:
/// whether the table has an `id`, and whether it records the snapshot
/// the caller saw.
pub const STAMPED: &[(&str, bool, bool)] = &[
    ("property", false, false),
    ("source", false, false),
    ("schema_comment", false, false),
    ("load", true, false),
    ("relationship", true, false),
    ("question", true, false),
    ("decision", true, false),
    ("approval", true, true),
];

/// The tables the server alone writes.
pub const SERVERS: &[&str] = &["statement", "check_result", "measurement", "lineage"];

/// The tables a person writes and an agent does not.
pub const PERSONS: &[&str] = &["decision", "approval"];

/// The table that holds the stated facts, as the plan names it.
pub fn fact_table() -> FactTable {
    FactTable {
        table: Name {
            catalog: LAKE.to_string(),
            schema: LEDGER.to_string(),
            object: "statement".to_string(),
        },
        subject: "subject".to_string(),
        key: "key".to_string(),
    }
}

const WHO: &str = "actor_kind VARCHAR, actor VARCHAR, stated_at TIMESTAMPTZ";

/// A subject as its written form and its parts.
const SUBJECT: &str =
    "subject VARCHAR, schema_name VARCHAR, object_name VARCHAR, column_name VARCHAR";

/// What the lake offers for looking at a table: the texts that stand
/// for no value in a file, and table macros that take a table by name.
fn functions() -> Vec<String> {
    vec![
        // the texts that stand for no value in a delivered file, for a
        // load to pass to its reader. A source's own list is a macro of
        // its `_build` that adds to this one or takes from it. `NA` is
        // not on it: it is a code in real files, of a country among others.
        "CREATE MACRO gloss.empty_texts() AS ['', 'NULL', 'null', 'None', 'NaN', 'nan', 'N/A', \
         'n/a', '#N/A', '#NULL!', '#REF!', '#VALUE!', '#DIV/0!', '#NAME?', '#NUM!', '#ERR', \
         '-', '--', '---', '?', '??']"
            .to_string(),
        // what a table's text columns hold. The values the engine's own
        // casts and a few common date formats read are counted; every
        // other value is reduced to its shape, a digit to 9 and a run of
        // letters to A, and the commonest shapes come back with their
        // count and an example. So a format nobody listed is shown, not
        // hidden. A shape is listed when it covers a twentieth of those
        // values, so free text lists none and says how many shapes it
        // has. Digits with a leading zero are no number: as one they
        // would lose the zero, so they are shown as a shape.
        "CREATE MACRO gloss.text_shape(t) AS TABLE \
         WITH k AS (SELECT *, row_number() OVER () AS position FROM (UNPIVOT (SELECT min(typeof(COLUMNS(*))) FROM query_table(t)) ON COLUMNS(*) INTO NAME column_name VALUE kind)), \
         u AS (UNPIVOT (SELECT COLUMNS(*)::VARCHAR FROM query_table(t)) ON COLUMNS(*) INTO NAME column_name VALUE v), \
         d AS (SELECT column_name, k.position, v, count(*) AS n FROM u JOIN k USING (column_name) WHERE k.kind = 'VARCHAR' GROUP BY ALL), \
         r AS (SELECT column_name, position, v, n, \
           list_contains(gloss.empty_texts(), v) OR trim(v) IN ('', 'NA') AS empty_text, \
           TRY_CAST(v AS DOUBLE) IS NOT NULL AND NOT regexp_matches(v, '^-?0[0-9]') AS number, \
           regexp_full_match(v, '-?[0-9][0-9., ]*,[0-9., ]*') AS number_with_comma, \
           TRY_CAST(v AS TIMESTAMPTZ) IS NOT NULL AS date_iso, \
           length(v) = 8 AND try_strptime(v, '%Y%m%d') IS NOT NULL AS date_compact, \
           try_strptime(v, ['%d/%m/%Y', '%d.%m.%Y', '%d-%m-%Y']) AS day_first, try_strptime(v, ['%m/%d/%Y', '%m.%d.%Y', '%m-%d-%Y']) AS month_first, \
           try_strptime(v, ['%d-%b-%y', '%d-%b-%Y', '%d %b %Y', '%d %B %Y', '%b %d, %Y', '%B %d, %Y']) IS NOT NULL AS month_named FROM d), \
         o AS (SELECT *, NOT (empty_text OR number OR number_with_comma OR date_iso OR date_compact OR month_named \
           OR day_first IS NOT NULL OR month_first IS NOT NULL) AS other, \
           regexp_replace(regexp_replace(v, '[0-9]', '9', 'g'), '\\p{L}+', 'A', 'g')[:40] AS shape FROM r), \
         s AS (SELECT column_name, shape, sum(n)::BIGINT AS n, min(v) AS example FROM o WHERE other GROUP BY ALL) \
         SELECT o.column_name, sum(n)::BIGINT AS filled, arg_max(v, n) AS commonest_value, \
           coalesce(sum(n) FILTER (empty_text), 0)::BIGINT AS empty_texts, \
           coalesce(sum(n) FILTER (number), 0)::BIGINT AS numbers, \
           coalesce(sum(n) FILTER (number_with_comma), 0)::BIGINT AS numbers_with_comma, \
           coalesce(sum(n) FILTER (date_iso), 0)::BIGINT AS dates_iso, \
           coalesce(sum(n) FILTER (date_compact), 0)::BIGINT AS dates_compact, \
           coalesce(sum(n) FILTER (day_first IS NOT NULL), 0)::BIGINT AS dates_day_first, \
           coalesce(sum(n) FILTER (month_first IS NOT NULL), 0)::BIGINT AS dates_month_first, \
           coalesce(sum(n) FILTER (month_named), 0)::BIGINT AS dates_month_named, \
           coalesce(sum(n) FILTER (day_first <> month_first), 0)::BIGINT AS dates_two_readings, \
           coalesce(sum(n) FILTER (other), 0)::BIGINT AS other, \
           (SELECT count(*) FROM s WHERE s.column_name = o.column_name) AS other_shapes, \
           (SELECT coalesce(list({'shape': shape, 'values': n, 'example': example} ORDER BY n DESC, shape)[:5], []) \
            FROM s WHERE s.column_name = o.column_name \
              AND s.n * 20 >= (SELECT sum(n) FROM s x WHERE x.column_name = o.column_name)) AS other_commonest \
         FROM o GROUP BY o.column_name, o.position ORDER BY o.position"
            .to_string(),
        // how far the values of two columns are the same set: a candidate
        // for a relationship, or two sources that share their codes
        "CREATE MACRO gloss.value_overlap(a, ak, b, bk) AS TABLE \
         WITH l AS (SELECT ak AS v, count(*) AS n FROM query_table(a) WHERE ak IS NOT NULL GROUP BY ALL), \
              r AS (SELECT DISTINCT bk AS v FROM query_table(b) WHERE bk IS NOT NULL) \
         SELECT (SELECT count(*) FROM l) AS a_values, (SELECT count(*) FROM r) AS b_values, \
                (SELECT count(*) FROM l WHERE v IN (FROM r)) AS shared_values, \
                (SELECT coalesce(sum(n), 0)::BIGINT FROM l WHERE v NOT IN (FROM r)) AS a_rows_outside, \
                (SELECT list(v::VARCHAR ORDER BY n DESC)[:5] FROM l WHERE v NOT IN (FROM r)) AS a_only, \
                (SELECT list(v::VARCHAR ORDER BY v)[:5] FROM r WHERE v NOT IN (SELECT v FROM l)) AS b_only"
            .to_string(),
        // the keys that repeat: `k` is a column, or several in brackets
        "CREATE MACRO gloss.key_repeats(t, k) AS TABLE \
         SELECT k AS key, count(*) AS rows FROM query_table(t) WHERE k IS NOT NULL \
         GROUP BY ALL HAVING count(*) > 1"
            .to_string(),
        // the keys of one table that another does not hold
        "CREATE MACRO gloss.orphans(c, ck, p, pk) AS TABLE \
         SELECT ck AS key, count(*) AS rows FROM query_table(c) \
         WHERE ck IS NOT NULL AND ck NOT IN (SELECT pk FROM query_table(p) WHERE pk IS NOT NULL) \
         GROUP BY ALL"
            .to_string(),
    ]
}

/// The lake's columns with each one's type as the engine classes it,
/// whatever its parameters: the type without them (`DECIMAL`, `LIST`)
/// and its category (`NUMERIC`, `DATETIME`, `COMPOSITE`, ...).
fn catalog_columns() -> String {
    format!(
        "CREATE VIEW gloss.catalog_columns AS \
         SELECT k.* REPLACE (s.schema_name AS schema_name), y.base_type, y.type_category \
         FROM duckdb_columns() k JOIN gloss.catalog_schemas s ON s.schema_oid = k.schema_oid \
         LEFT JOIN ({TYPES}) y ON y.type_oid = k.data_type_id \
         WHERE k.database_name = current_database()"
    )
}

/// One part of a name as a subject writes it: in quotes where it holds
/// a dot or a quote, as `Subject` writes it.
fn written() -> String {
    "CREATE MACRO gloss.written(part) AS CASE \
       WHEN part = '' OR contains(part, '.') OR contains(part, '\"') \
       THEN '\"' || replace(part, '\"', '\"\"') || '\"' ELSE part END"
        .to_string()
}

/// The subject of a schema, of one of its objects, or of a column of
/// one: the one written form of a name, the same as `Subject` writes.
/// Every read that names a table or a column names it through this.
fn subject() -> String {
    let schema =
        glossdb_plan::PARTS
            .iter()
            .fold("gloss.written(s)".to_string(), |otherwise, part| {
                format!(
                    "CASE WHEN ends_with(s, '.{part}') \
                 THEN gloss.written(s[:-{}]) || '.{part}' ELSE {otherwise} END",
                    part.len() + 2
                )
            });
    format!(
        "CREATE MACRO gloss.subject(s, o, c) AS {schema} \
         || coalesce('.' || gloss.written(o), '') || coalesce('.' || gloss.written(c), '')"
    )
}

fn statements() -> Vec<String> {
    let seed = |name: &str, shape: &str, description: &str| {
        format!(
            "INSERT INTO gloss.property VALUES ('{name}', '{}', '{}', 'server', 'glossdb', now())",
            shape.replace('\'', "''"),
            description.replace('\'', "''")
        )
    };
    vec![
        "CREATE SCHEMA gloss".to_string(),
        // the server's own checks, as in any schema of the lake
        "CREATE SCHEMA gloss._checks".to_string(),
        written(),
        subject(),
        // the lake's catalog with a schema named whole: a tree, or a
        // tree and its part. The engine names a schema by its last name.
        "CREATE VIEW gloss.catalog_schemas AS \
         SELECT s.database_name, coalesce(s.parent_schema || '.', '') || s.schema_name AS schema_name, \
                coalesce(s.parent_schema, s.schema_name) AS tree, \
                CASE WHEN s.parent_schema IS NOT NULL THEN s.schema_name END AS part, s.oid AS schema_oid \
         FROM duckdb_schemas() s WHERE s.database_name = current_database()"
            .to_string(),
        "CREATE VIEW gloss.catalog_tables AS \
         SELECT t.* REPLACE (s.schema_name AS schema_name) \
         FROM duckdb_tables() t JOIN gloss.catalog_schemas s ON s.schema_oid = t.schema_oid \
         WHERE t.database_name = current_database()"
            .to_string(),
        "CREATE VIEW gloss.catalog_views AS \
         SELECT v.* REPLACE (s.schema_name AS schema_name) \
         FROM duckdb_views() v JOIN gloss.catalog_schemas s ON s.schema_oid = v.schema_oid \
         WHERE v.database_name = current_database() AND NOT v.internal"
            .to_string(),
        catalog_columns(),
        // a property: a key a comment may carry, and the shape of its
        // value as DuckDB writes a structure; no shape admits any value
        format!("CREATE TABLE gloss.property (name VARCHAR, shape VARCHAR, description VARCHAR, {WHO})"),
        // a source: a place outside the lake that a load reads under
        format!("CREATE TABLE gloss.source (name VARCHAR, location VARCHAR, description VARCHAR, {WHO})"),
        // a schema's comment, each time one was written: the engine keeps
        // none for a schema. The newest row is the comment.
        format!("CREATE TABLE gloss.schema_comment (schema_name VARCHAR, comment VARCHAR, {WHO})"),
        // a load asked for: the kept query whose table is to be read
        // again from its source
        format!("CREATE TABLE gloss.load (id VARCHAR, query VARCHAR, note VARCHAR, {WHO})"),
        // every fact as it was stated or withdrawn (value NULL), with the
        // reason its comment gave
        format!(
            "CREATE TABLE gloss.statement (id VARCHAR, {SUBJECT}, key VARCHAR, value VARCHAR, \
             reason VARCHAR, decision_id VARCHAR, {WHO})"
        ),
        format!(
            "CREATE TABLE gloss.relationship (id VARCHAR, from_table VARCHAR, from_columns VARCHAR[], \
             to_table VARCHAR, to_columns VARCHAR[], note VARCHAR, decision_id VARCHAR, {WHO})"
        ),
        format!(
            "CREATE TABLE gloss.question (id VARCHAR, subjects VARCHAR[], question VARCHAR, \
             evidence VARCHAR, form VARCHAR, proposal VARCHAR, {WHO})"
        ),
        format!("CREATE TABLE gloss.decision (id VARCHAR, question_id VARCHAR, answer VARCHAR, note VARCHAR, value VARCHAR, {WHO})"),
        // an approval is of a subject as it stood at a snapshot
        format!("CREATE TABLE gloss.approval (id VARCHAR, subject VARCHAR, note VARCHAR, snapshot_id BIGINT, {WHO})"),
        // a check as run: the rows that break its rule, a few of them, or
        // why it could not run
        "CREATE TABLE gloss.check_result (check_view VARCHAR, schema_name VARCHAR, \
         object_name VARCHAR, rule VARCHAR, severity VARCHAR, broken_rows BIGINT, sample VARCHAR, error VARCHAR, \
         checked_at TIMESTAMPTZ, snapshot_id BIGINT)"
            .to_string(),
        // a measurement: one number about a subject, or about one part
        // of it; or why the measure could not run
        format!(
            "CREATE TABLE gloss.measurement ({SUBJECT}, measure VARCHAR, part VARCHAR, \
             value DOUBLE, error VARCHAR, measured_at TIMESTAMPTZ, snapshot_id BIGINT)"
        ),
        // lineage: what is in an object or in one of its columns. `role`
        // says whether the source flows into the value or decides the
        // rows; `query` names the view whose result the subject is, none
        // for a table a statement filled.
        format!(
            "CREATE TABLE gloss.lineage ({SUBJECT}, role VARCHAR, source_kind VARCHAR, \
             source VARCHAR, source_schema VARCHAR, source_object VARCHAR, source_column VARCHAR, \
             source_key VARCHAR, query VARCHAR, derived_at TIMESTAMPTZ)"
        ),
        // drift: a measurement that differs from the one before it, or a
        // part that came or went. Two numbers closer than one part in a
        // billion are the same number: a sum of floating point values
        // does not come out the same twice.
        "CREATE VIEW gloss.drift AS \
         WITH m AS (SELECT subject, measure, part, value, snapshot_id \
                    FROM lake.gloss.measurement WHERE error IS NULL), \
         run AS (SELECT DISTINCT subject, measure, snapshot_id FROM m), \
         seq AS (SELECT *, lag(snapshot_id) OVER w AS snapshot_before, row_number() OVER w AS n \
                 FROM run WINDOW w AS (PARTITION BY subject, measure ORDER BY snapshot_id NULLS LAST)), \
         cur AS (SELECT s.subject, s.measure, s.snapshot_id, s.snapshot_before, m.part, m.value \
                 FROM seq s JOIN m ON m.subject = s.subject AND m.measure = s.measure \
                  AND m.snapshot_id IS NOT DISTINCT FROM s.snapshot_id WHERE s.n > 1), \
         prev AS (SELECT s.subject, s.measure, s.snapshot_id, s.snapshot_before, m.part, m.value \
                  FROM seq s JOIN m ON m.subject = s.subject AND m.measure = s.measure \
                   AND m.snapshot_id = s.snapshot_before WHERE s.n > 1) \
         SELECT coalesce(cur.subject, prev.subject) AS subject, \
                coalesce(cur.measure, prev.measure) AS measure, \
                coalesce(cur.part, prev.part) AS part, \
                coalesce(cur.snapshot_id, prev.snapshot_id) AS snapshot_id, \
                coalesce(cur.snapshot_before, prev.snapshot_before) AS snapshot_before, \
                prev.value AS before, cur.value AS value \
         FROM cur FULL JOIN prev ON cur.subject = prev.subject AND cur.measure = prev.measure \
          AND cur.part = prev.part AND cur.snapshot_id IS NOT DISTINCT FROM prev.snapshot_id \
         WHERE cur.value IS DISTINCT FROM prev.value \
           AND NOT (cur.value IS NOT NULL AND prev.value IS NOT NULL \
                    AND abs(cur.value - prev.value) \
                        <= 1e-9 * greatest(abs(cur.value), abs(prev.value)))"
            .to_string(),
        // what moved in the writes that stated a fact resting on a decision
        // the newest result of each check that is still a view of the
        // lake: a check that was dropped leaves its history and no state.
        // A check of the lake's own is tested with the server; one
        // written in the lake is tested by nobody
        "CREATE VIEW gloss.check_state AS \
         SELECT r.check_view, r.rule, r.severity, \
                CASE WHEN r.schema_name = 'gloss._checks' THEN 'built-in' ELSE 'untested' END AS tested, \
                r.broken_rows, r.sample, r.error, r.checked_at, r.snapshot_id, r.schema_name \
         FROM lake.gloss.check_result r \
         WHERE EXISTS (SELECT 1 FROM lake.gloss.catalog_views v WHERE v.database_name = current_database() \
                       AND v.schema_name = r.schema_name AND v.view_name = r.object_name) \
         QUALIFY row_number() OVER (PARTITION BY r.check_view \
                                    ORDER BY r.snapshot_id DESC NULLS FIRST) = 1"
            .to_string(),
        "CREATE VIEW gloss.decision_effect AS \
         SELECT DISTINCT s.decision_id, d.* FROM lake.gloss.statement s \
         JOIN lake.gloss.drift d ON d.snapshot_id = s.snapshot_id WHERE s.decision_id IS NOT NULL"
            .to_string(),
        // the newest value of one measure of one subject, for a check to read
        "CREATE MACRO gloss.measured(s, m, p := '') AS (SELECT value FROM lake.gloss.measurement \
         WHERE subject = s AND measure = m AND part = p \
         ORDER BY snapshot_id DESC NULLS FIRST LIMIT 1)"
            .to_string(),
        // the newest stated value of one key on one subject, for a query to read
        "CREATE MACRO gloss.fact(s, k) AS (SELECT value::JSON FROM lake.gloss.statement \
         WHERE subject = s AND key = k ORDER BY stated_at DESC LIMIT 1)"
            .to_string(),
        seed(
            CHECK,
            r#"{"rule":"VARCHAR","severity":"ENUM('minor','major','critical')"}"#,
            "On a view: each row it returns breaks the rule stated here. `severity` says how \
             much a broken row matters to those who read the data: minor, major or critical; \
             major where there is no reason for another. The server runs the view when \
             something it reads changed, and stores the count and a few of the rows.",
        ),
        seed(
            MEASURE,
            r#"{"of":"VARCHAR"}"#,
            "On a view: it returns a number about the table or column named in `of`, as `value`, \
             or one per part as `part` and `value`. The server runs it when something it reads \
             changed, and stores the numbers.",
        ),
        seed(
            TABLE,
            r#""VARCHAR""#,
            "On a view: the server keeps the rows the view returns in the table named here, as \
             `<schema>.<table>`, and brings it up to date when something the view reads changed.",
        ),
        seed(
            LOAD,
            r#""VARCHAR""#,
            "On a view that carries `table`: the view reads files under the location of the \
             source named here (gloss.source). Its table is read again when a row of gloss.load \
             asks for it.",
        ),
        seed(
            "tolerance",
            r#""DOUBLE""#,
            "On a column: how far its value may differ from the figure it must agree with and \
             still count as equal, in the column's unit. A check reads it.",
        ),
        seed(
            KEY,
            r#"["VARCHAR"]"#,
            "On a view that carries `table`: the columns that tell its rows apart. The table is \
             brought up to date row by row: rows deleted, values updated, rows inserted.",
        ),
    ]
}

/// Whether the lake holds the ledger.
pub fn present(session: &Session) -> Result<bool, EngineError> {
    Ok(!session
        .texts(
            &format!(
                "SELECT 1 FROM duckdb_schemas() WHERE database_name = '{LAKE}' AND schema_name = '{LEDGER}'"
            ),
            &[],
        )?
        .is_empty())
}

/// The ledger, created in the open transaction.
pub fn create(session: &Session) -> Result<(), EngineError> {
    statements()
        .iter()
        .chain(&functions())
        .try_for_each(|sql| session.run(sql))
}
