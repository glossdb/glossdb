//! What agents are served: every statement on the page and in the kits runs, in their order, on a new lake,
//! and every read listed in `gloss.reads` gives the columns it names.

use std::time::Duration;

use glossdb_core::Lake;
use glossdb_engine::{Caller, Limits};

#[tokio::test(flavor = "multi_thread")]
async fn every_statement_of_the_served_page_and_the_kits_runs() {
    let dir = tempfile::tempdir().unwrap();
    let limits = Limits {
        connections: 4,
        wait: Duration::from_secs(5),
        deadline: Duration::from_secs(120),
        answer_chars: 45_000,
    };
    let lake = Lake::open(&glossdb_engine::start::workspace(dir.path()), limits).unwrap();
    let file = dir.path().join("t.csv");
    std::fs::write(&file, "k,v\n1,0.2\n2,\n").unwrap();
    let names = [
        ("<source>", "s"),
        ("<table>", "t"),
        ("<key>", "k"),
        ("<column>", "v"),
        ("<check>", "c1"),
        ("<output>", "c"),
        ("<view>", "o"),
        ("<question id>", "q1"),
        ("<period>", "k"),
        ("<dimension>", "k"),
        ("<measure>", "v"),
        ("<other table>", "t"),
        ("<other key>", "k"),
        ("<time>", "k"),
        ("<from>", "k"),
        ("<property>", "unit"),
    ];
    // the page first, then the kits, the skills of a line of business that a server may serve beside them
    let kits = ["finance", "supply-chain", "marketing"].map(|name| {
        let path = format!("{}/../../kits/{name}/SKILL.md", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(path).unwrap()
    });
    let served = std::iter::once(glossdb_server::REFERENCE).chain(kits.iter().map(String::as_str));
    let mut blocks = 0;
    for (i, part) in served.flat_map(|text| text.split("```").enumerate()) {
        // the odd parts are fenced; the first line says what kind of call the block is
        let Some((kind, body)) = part.split_once('\n').filter(|_| i % 2 == 1) else {
            continue;
        };
        let mut sql = body.replace("<file>", &file.display().to_string());
        for (placeholder, name) in names {
            sql = sql.replace(placeholder, name);
        }
        let last = lake
            .read(
                Caller::new(),
                "SELECT max(snapshot_id) AS n FROM lake.snapshots()",
            )
            .await
            .unwrap();
        sql = sql.replace("<snapshot_id>", &last[0][0]["n"].to_string());
        match kind.trim() {
            "sql" => {
                let answer = lake.write("agent:a", "as the page says", &sql).await;
                let answer = answer.unwrap_or_else(|e| panic!("block {i}: {e}\n{sql}"));
                assert!(
                    answer.failed_after_call.is_empty(),
                    "block {i}: {:?}",
                    answer.failed_after_call
                );
                assert!(
                    answer.state_after_call.facts_not_understood.is_empty(),
                    "block {i}"
                );
                assert!(answer.state_after_call.views_broken.is_empty(), "block {i}");
            }
            "sql read" => {
                lake.read(Caller::new(), &sql)
                    .await
                    .unwrap_or_else(|e| panic!("block {i}: {e}\n{sql}"));
            }
            other => panic!(
                "block {i} is fenced as `{other}`: the page fences `sql` (a writing call) or `sql read`"
            ),
        }
        blocks += 1;
    }
    assert!(blocks > 0);

    let listed = lake
        .read(
            Caller::new(),
            "SELECT call, gives, (SELECT max(snapshot_id) FROM lake.snapshots()) AS n FROM gloss.reads",
        )
        .await
        .unwrap();
    for row in &listed[0] {
        let mut call = row["call"].as_str().unwrap().to_string();
        let newest = row["n"].to_string();
        for (placeholder, name) in names.into_iter().chain([
            ("<schema>", "s"),
            ("<table, view or macro>", "t"),
            ("<from snapshot>", newest.as_str()),
            ("<to snapshot>", newest.as_str()),
        ]) {
            call = call.replace(placeholder, name);
        }
        let columns = lake
            .read(Caller::new(), &format!("DESCRIBE FROM {call}"))
            .await
            .unwrap_or_else(|e| panic!("{call}: {e}"));
        let columns: Vec<&str> = columns[0]
            .iter()
            .map(|c| c["column_name"].as_str().unwrap())
            .collect();
        assert_eq!(columns.join(", "), row["gives"], "{call}");
    }
}
