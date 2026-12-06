//! What the tests share: a lake in a temporary folder, a writing call, a read, and a source with one file.
#![allow(dead_code)]

use std::time::Duration;

use glossdb_core::{Answer, Call, Mark, call, open};
use glossdb_engine::{Caller, Db, Error, Limits, Row};

pub struct Lake {
    pub db: Db,
    pub dir: tempfile::TempDir,
}

pub fn lake() -> Lake {
    let dir = tempfile::tempdir().unwrap();
    let limits = Limits {
        readers: 4,
        queue_wait: Duration::from_secs(5),
        deadline: Duration::from_secs(120),
        tries: 4,
    };
    let catalog = dir.path().join("catalog.ducklake").display().to_string();
    let data = dir.path().join("data/").display().to_string();
    Lake {
        db: open(&catalog, &data, limits).unwrap(),
        dir,
    }
}

impl Lake {
    pub async fn rows(&self, sql: &str) -> Vec<Row> {
        let sql = sql.to_string();
        self.db
            .read(Caller::new(), move |s| s.rows(&sql, &[]))
            .await
            .unwrap()
    }

    /// A writing call, as a caller sends it.
    pub async fn write(&self, actor: &str, reason: &str, sql: &str) -> Result<Answer, Error> {
        let statements = self
            .db
            .pieces(sql)?
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        let c = Call {
            actor: actor.into(),
            reason: reason.into(),
            id: "c".into(),
            statements,
        };
        self.db
            .write(move |s| call(s, &c, 4, &Mark::new(usize::MAX)))
            .await
    }

    pub fn file(&self, name: &str, text: &str) -> String {
        let path = self.dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        path.display().to_string()
    }

    /// A source `s` whose file fills the table `s.t` (k, n, v) by the key `k`, loaded once.
    pub async fn source(&self) -> Answer {
        let file = self.file("t.csv", "k,n,v\n1,a,0.2\n2,b,\n3,c,0.1\n");
        self.write("agent:a", "a source is set up", &format!(
            "INSERT INTO gloss.schema_comment VALUES ('s', '{{\"source\": {{\"location\": \"here\", \"delivery\": \"merge\"}}, \"owner\": \"p\"}}');
             CREATE SCHEMA s; CREATE SCHEMA s._build; CREATE SCHEMA s._checks;
             CREATE VIEW s._build.t AS FROM read_csv('{file}');
             COMMENT ON VIEW s._build.t IS '{{\"table\": [\"s\", \"t\"], \"key\": [\"k\"]}}';
             INSERT INTO gloss.load VALUES ('s', 'first')")).await.unwrap()
    }

    pub async fn load(&self, text: &str) -> Answer {
        self.file("t.csv", text);
        self.write(
            "person:p",
            "a delivery",
            "INSERT INTO gloss.load VALUES ('s', 'again')",
        )
        .await
        .unwrap()
    }
}

/// The rows of one list of an answer's state, as (name, what, number).
pub fn got(rows: &[Row], name: &str, what: &str, number: &str) -> Vec<(String, String, i64)> {
    let text = |r: &Row, k: &str| {
        r.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    rows.iter()
        .map(|r| {
            (
                text(r, name),
                text(r, what),
                r.get(number)
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1),
            )
        })
        .collect()
}
