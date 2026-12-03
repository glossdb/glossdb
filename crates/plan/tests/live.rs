//! The crate against the plans the pinned engine binds, on a new lake.
//! The schema `s`, its tables and columns and the properties `p` and `q`
//! carry no meaning.

use glossdb_core::{Actor, ActorKind, Config, Lake, Outcome, rows_as_text};
use glossdb_plan::bound::Operator;
use glossdb_plan::lineage::lineage;
use glossdb_plan::parsed::{Relation, relations};
use glossdb_plan::{Entry, FactTable, Kind, Lineage, Name, Source, Statement, Unread, statements};
use std::collections::BTreeSet;

fn person() -> Actor {
    Actor {
        kind: ActorKind::Person,
        id: "p1".into(),
    }
}

async fn read(plane: &Lake, sql: &str) -> Vec<Vec<Option<String>>> {
    let called = plane
        .call(person(), None, sql, None)
        .await
        .expect("the read runs");
    match called.outcomes.last() {
        Some(Outcome::Rows { batches, .. }) => rows_as_text(batches),
        other => panic!("no read: {other:?}"),
    }
}

async fn write(plane: &Lake, sql: &str) {
    plane
        .call(person(), None, sql, Some("r1"))
        .await
        .expect("the write commits");
}

/// The plan the engine binds for `sql`, read.
async fn planned(plane: &Lake, sql: &str) -> Result<Vec<Statement>, Unread> {
    let quoted = sql.replace('\'', "''");
    let json = read(plane, &format!("SELECT json_serialize_plan('{quoted}')")).await;
    statements(json[0][0].as_deref().expect("a plan or an error, as JSON"))
}

fn name(schema: &str, object: &str) -> Name {
    Name {
        catalog: "lake".into(),
        schema: schema.into(),
        object: object.into(),
    }
}

fn facts() -> FactTable {
    FactTable {
        table: name("gloss", "statement"),
        subject: "subject".into(),
        key: "key".into(),
    }
}

fn column(object: &str, column: &str) -> Source {
    Source::Column {
        table: name("s", object),
        column: Some(column.into()),
    }
}

fn fact(subject: &str, key: &str) -> Source {
    Source::Fact {
        subject: Some(subject.into()),
        key: Some(key.into()),
    }
}

fn rows_of(statement: &Statement) -> &Operator {
    statement
        .rows
        .as_ref()
        .expect("the statement has rows")
        .as_ref()
        .expect("its rows are read")
}

async fn lineage_of(plane: &Lake, sql: &str) -> Lineage {
    let planned = planned(plane, sql).await.expect("the engine plans it");
    lineage(rows_of(&planned[0]), &facts()).expect("the lineage is read")
}

fn set(sources: &[Source]) -> BTreeSet<Source> {
    sources.iter().cloned().collect()
}

const SETUP: &str = r#"CREATE SCHEMA s;
    CREATE TABLE s.t AS SELECT * FROM (VALUES (1, 2.0, 'x'), (2, 96.0, 'y'), (3, 5.0, 'x')) v(a, n, c);
    CREATE TABLE s.u AS SELECT * FROM (VALUES (1, 'k'), (3, 'l')) v(a, d);
    INSERT INTO gloss.property (name, shape, description) VALUES ('p', NULL, 'd'), ('q', NULL, 'd');
    COMMENT ON COLUMN s.t.n IS '{"p": 0.5, "reason": "w1"}';
    COMMENT ON TABLE s.t IS '{"q": 1, "reason": "w2"}';
    CREATE VIEW s.v1 AS SELECT a, n, c FROM s.t WHERE a > gloss.fact('s.t', 'q')::INT;
    CREATE VIEW s.v2 AS SELECT a, n * gloss.fact('s.t.n', 'p')::DOUBLE AS m, upper(c) AS e FROM s.v1;"#;

async fn lake(dir: &std::path::Path) -> Lake {
    let plane = Lake::open(Config::directory(dir))
        .await
        .expect("the lake opens");
    write(&plane, SETUP).await;
    plane
}

#[tokio::test]
async fn each_statement_is_named_by_its_kind_and_what_it_writes() {
    let dir = tempfile::tempdir().unwrap();
    let plane = lake(dir.path()).await;
    for (sql, kind) in [
        ("SELECT a FROM s.v2", Kind::Query),
        (
            "INSERT INTO s.u SELECT a, c FROM s.t",
            Kind::Insert(name("s", "u")),
        ),
        (
            "UPDATE s.t SET n = 1 WHERE a = 2",
            Kind::Update(name("s", "t")),
        ),
        ("DELETE FROM s.t WHERE a = 1", Kind::Delete(name("s", "t"))),
        (
            "CREATE TABLE s.k AS SELECT a FROM s.v2",
            Kind::CreateTable(name("s", "k")),
        ),
        (
            "CREATE OR REPLACE VIEW s.v2 AS SELECT a FROM s.t",
            Kind::CreateView(name("s", "v2")),
        ),
        (
            "DROP VIEW s.v2",
            Kind::Drop {
                entry: Entry::View,
                name: name("s", "v2"),
            },
        ),
        (
            "DROP TABLE s.u",
            Kind::Drop {
                entry: Entry::Table,
                name: name("s", "u"),
            },
        ),
        (
            "COMMENT ON COLUMN s.t.n IS 'x'",
            Kind::Comment {
                entry: Entry::Table,
                name: name("s", "t"),
                column: Some("n".into()),
            },
        ),
        (
            "COMMENT ON VIEW s.v1 IS 'x'",
            Kind::Comment {
                entry: Entry::View,
                name: name("s", "v1"),
                column: None,
            },
        ),
        (
            "ALTER TABLE s.t ADD COLUMN z INTEGER",
            Kind::Alter(name("s", "t")),
        ),
        ("SET memory_limit = '1GB'", Kind::Set("memory_limit".into())),
    ] {
        let planned = planned(&plane, sql).await.expect(sql);
        assert_eq!(planned.len(), 1, "{sql}");
        assert_eq!(planned[0].kind, kind, "{sql}");
    }
    // several statements are planned one by one
    let two = planned(&plane, "SELECT 1; DELETE FROM s.u").await.unwrap();
    assert_eq!(
        two.iter().map(|s| s.kind.clone()).collect::<Vec<_>>(),
        vec![Kind::Query, Kind::Delete(name("s", "u"))]
    );
}

#[tokio::test]
async fn a_column_names_the_columns_and_the_facts_in_it_through_views_and_macros() {
    let dir = tempfile::tempdir().unwrap();
    let plane = lake(dir.path()).await;
    let read = lineage_of(&plane, "SELECT * FROM s.v2").await;
    let values: Vec<BTreeSet<Source>> = read.columns.iter().map(|c| c.value.clone()).collect();
    assert_eq!(
        values,
        vec![
            set(&[column("t", "a")]),
            set(&[column("t", "n"), fact("s.t.n", "p")]),
            set(&[column("t", "c")]),
        ]
    );
    // the filter of the view below decides the rows of the one above
    assert_eq!(read.rows, set(&[column("t", "a"), fact("s.t", "q")]));
}

#[tokio::test]
async fn what_the_lineage_leaves_out_of_a_column_does_not_change_it() {
    let dir = tempfile::tempdir().unwrap();
    let plane = lake(dir.path()).await;
    let read = lineage_of(&plane, "SELECT * FROM s.v2").await;
    let names = ["a", "m", "e"];
    for source in ["n", "c"] {
        let value = |name: &'static str| async move {
            format!("SELECT list({name} ORDER BY a)::VARCHAR FROM s.v2")
        };
        let mut before = Vec::new();
        for name in names {
            before.push(read_one(&plane, &value(name).await).await);
        }
        let change = if source == "n" {
            "UPDATE s.t SET n = n + 1"
        } else {
            "UPDATE s.t SET c = c || 'z'"
        };
        write(&plane, change).await;
        for (i, name) in names.into_iter().enumerate() {
            let after = read_one(&plane, &value(name).await).await;
            let named = read.columns[i].value.contains(&column("t", source));
            assert_eq!(
                before[i] != after,
                named,
                "column {name} against a change of {source}"
            );
        }
    }
}

async fn read_one(plane: &Lake, sql: &str) -> Option<String> {
    read(plane, sql).await[0][0].clone()
}

#[tokio::test]
async fn every_branch_of_a_union_and_every_shape_of_query_agrees_with_the_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let plane = lake(dir.path()).await;
    write(
        &plane,
        "CREATE VIEW s.w AS
           WITH j AS (SELECT t.a, t.n, u.d FROM s.t LEFT JOIN s.u USING (a)),
                g AS (SELECT c, sum(n) AS total, count(*) AS rows, list(a) AS members FROM s.t GROUP BY c)
           SELECT a, n, d, 'j' AS side FROM j WHERE a IN (SELECT a FROM s.u)
           UNION ALL SELECT rows, total, c, 'g' FROM g
           UNION ALL SELECT unnest(members), total, c, 'm' FROM g
           UNION ALL SELECT DISTINCT a, n, c, 'd' FROM s.t ORDER BY 1 LIMIT 10",
    )
    .await;
    let read = lineage_of(&plane, "SELECT * FROM s.w").await;
    let catalog = read_cells(&plane, "SELECT regexp_replace(data_type, '\\(.*', '') FROM duckdb_columns() WHERE schema_name = 's' AND table_name = 'w' ORDER BY column_index").await;
    assert_eq!(
        read.columns
            .iter()
            .map(|c| c.kind.clone())
            .collect::<Vec<_>>(),
        catalog
    );
    // the third column takes a value from each of the four branches
    assert_eq!(
        read.columns[2].value,
        set(&[column("u", "d"), column("t", "c")])
    );
    // the first: a from the join, the count of a group, the unnested members, a again
    assert_eq!(
        read.columns[0].value,
        set(&[column("t", "a"), column("t", "c")])
    );
    assert!(read.rows.contains(&column("u", "a")));
}

async fn read_cells(plane: &Lake, sql: &str) -> Vec<String> {
    read(plane, sql)
        .await
        .into_iter()
        .filter_map(|r| r.into_iter().next().flatten())
        .collect()
}

#[tokio::test]
async fn a_fact_read_by_a_computed_subject_is_some_fact_and_names_what_computes_it() {
    let dir = tempfile::tempdir().unwrap();
    let plane = lake(dir.path()).await;
    let read = lineage_of(&plane, "SELECT gloss.fact('s.t.' || c, 'p') AS f FROM s.t").await;
    // which fact is read depends on the data: no subject, no key, and
    // the column the subject is computed from
    assert_eq!(
        read.columns[0].value,
        set(&[
            Source::Fact {
                subject: None,
                key: None
            },
            column("t", "c")
        ])
    );
}

#[tokio::test]
async fn a_query_over_a_file_is_not_planned_and_the_engine_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let plane = lake(dir.path()).await;
    let file = dir.path().join("f.csv");
    std::fs::write(&file, "a,n\n1,2\n").unwrap();
    let unplanned = planned(
        &plane,
        &format!("SELECT * FROM read_csv('{}')", file.display()),
    )
    .await;
    // the engine binds it and cannot write the plan out: told apart
    // from a statement it refuses
    assert!(
        matches!(unplanned, Err(Unread::Unwritten(_))),
        "{unplanned:?}"
    );
    let unbound = planned(&plane, "SELECT * FROM s.nope").await;
    assert!(matches!(unbound, Err(Unread::Engine(_))), "{unbound:?}");
}

#[tokio::test]
async fn a_join_on_a_function_of_both_sides_and_a_branch_without_rows_are_read() {
    let dir = tempfile::tempdir().unwrap();
    let plane = lake(dir.path()).await;
    // the condition is no comparison of two sides: what it reads decides
    // the rows, and each side's columns keep their own source
    let read = lineage_of(
        &plane,
        "SELECT t.n, u.d FROM s.t JOIN s.u ON starts_with(t.c, u.d) OR t.a > u.a",
    )
    .await;
    assert_eq!(read.columns[0].value, set(&[column("t", "n")]));
    assert_eq!(read.columns[1].value, set(&[column("u", "d")]));
    assert_eq!(
        read.rows,
        set(&[
            column("t", "c"),
            column("u", "d"),
            column("t", "a"),
            column("u", "a")
        ])
    );
    // a count per row over a recursive read: the engine plans a branch
    // that returns no rows, and the count still names what it counts
    let read = lineage_of(
        &plane,
        "WITH RECURSIVE r AS (SELECT a, n FROM s.t UNION SELECT r.a, r.n + 1 FROM r WHERE r.n < 3)
         SELECT t.c, (SELECT count(DISTINCT r.n) FROM r WHERE r.a = t.a) FROM s.t",
    )
    .await;
    assert_eq!(read.columns[0].value, set(&[column("t", "c")]));
    assert!(read.columns[1].value.contains(&column("t", "n")));
}

#[test]
fn what_the_crate_does_not_know_is_refused_and_not_guessed() {
    let plan = |top: &str| format!(r#"{{"error": false, "plans": [{top}]}}"#);
    let scan = r#"{"type": "LOGICAL_GET", "children": [], "qname": {"path": ["system", "main", "range"]},
        "names": ["range"], "returned_types": [{"id": "BIGINT"}], "column_indexes": [{"index": 0}], "projection_ids": []}"#;
    let projection = |expression: &str, child: &str| {
        format!(
            r#"{{"type": "LOGICAL_PROJECTION", "children": [{child}], "expressions": [{expression}]}}"#
        )
    };
    let reference = |index: usize, kind: &str| {
        format!(
            r#"{{"expression_class": "BOUND_REF", "index": {index}, "return_type": {{"id": "{kind}"}}}}"#
        )
    };
    let facts = facts();
    let read = |json: String| {
        let statement = statements(&json).unwrap().remove(0);
        statement
            .rows
            .expect("a query has rows")
            .and_then(|rows| lineage(&rows, &facts))
    };
    // as the engine writes it, it is read
    assert!(read(plan(&projection(&reference(0, "BIGINT"), scan))).is_ok());
    // a reference past the input, and one of another type than its column
    assert!(matches!(
        read(plan(&projection(&reference(1, "BIGINT"), scan))),
        Err(Unread::Layout(_))
    ));
    assert!(matches!(
        read(plan(&projection(&reference(0, "VARCHAR"), scan))),
        Err(Unread::Layout(_))
    ));
    // an expression and an operator the crate has no reading for
    let unknown = r#"{"expression_class": "BOUND_NEW", "return_type": {"id": "BIGINT"}}"#;
    assert!(matches!(
        read(plan(&projection(unknown, scan))),
        Err(Unread::Expression(_))
    ));
    let window = format!(r#"{{"type": "LOGICAL_PIVOT", "children": [{scan}]}}"#);
    assert!(matches!(read(plan(&window)), Err(Unread::Operator(_))));
    // an operator with another number of children than it has
    let two = format!(
        r#"{{"type": "LOGICAL_PROJECTION", "children": [{scan}, {scan}], "expressions": []}}"#
    );
    assert!(matches!(read(plan(&two)), Err(Unread::Layout(_))));
    // a statement the crate has no name for keeps the plan's
    let other = statements(&plan(r#"{"type": "LOGICAL_ATTACH", "children": []}"#)).unwrap();
    assert_eq!(other[0].kind, Kind::Other("LOGICAL_ATTACH".into()));
}

#[tokio::test]
async fn a_file_a_query_reads_is_seen_in_its_parsed_tree() {
    let dir = tempfile::tempdir().unwrap();
    let plane = lake(dir.path()).await;
    let sql = "WITH f AS (SELECT * FROM read_csv(''d/f.csv'', header = true)) \
               SELECT * FROM f JOIN ''d/g.parquet'' USING (a) WHERE a IN (SELECT a FROM lake.s.t AT (VERSION => 1))";
    let json = read(&plane, &format!("SELECT json_serialize_sql('{sql}')")).await;
    let named = relations(json[0][0].as_deref().unwrap()).unwrap();
    let table = |catalog: &str, schema: &str, name: &str| Relation::Named {
        catalog: catalog.into(),
        schema: schema.into(),
        name: name.into(),
    };
    for expected in [
        Relation::Function {
            name: "read_csv".into(),
            texts: vec!["d/f.csv".into()],
        },
        table("", "", "d/g.parquet"),
        table("lake", "s", "t"),
    ] {
        assert!(named.contains(&expected), "{expected:?} in {named:?}");
    }
    // a name the query defines itself is none it reads
    assert!(!named.contains(&table("", "", "f")), "{named:?}");
    // only a query is parsed this way
    let refused = read(&plane, "SELECT json_serialize_sql('DROP TABLE s.t')").await;
    assert!(matches!(
        relations(refused[0][0].as_deref().unwrap()),
        Err(Unread::Engine(_) | Unread::Unwritten(_))
    ));
}

#[tokio::test]
async fn a_recursive_expression_holds_what_every_step_adds_to_a_column() {
    let dir = tempfile::tempdir().unwrap();
    let plane = lake(dir.path()).await;
    write(&plane, "CREATE TABLE s.e AS SELECT 1 AS x, 2 AS y, 3 AS z;").await;
    // each step swaps the two columns, so both end up in each
    let read = lineage_of(
        &plane,
        "WITH RECURSIVE r AS (SELECT x, y FROM s.e \
           UNION SELECT r.y, r.x FROM r JOIN s.e e ON e.z = r.x) \
         SELECT x FROM r",
    )
    .await;
    assert_eq!(
        read.columns[0].value,
        set(&[column("e", "x"), column("e", "y")])
    );
    assert!(read.rows.contains(&column("e", "z")));
}
