//! What the tests share: a lake in a temporary folder and a source with one file.
#![allow(dead_code)]

use std::time::Duration;

use glossdb_core::{Answer, Lake};
use glossdb_engine::{Caller, Error, Limits, Row};

pub struct Scratch {
    pub lake: Lake,
    pub dir: tempfile::TempDir,
}

pub fn lake() -> Scratch {
    let dir = tempfile::tempdir().unwrap();
    let limits = Limits {
        connections: 4,
        wait: Duration::from_secs(5),
        deadline: Duration::from_secs(120),
        answer_rows: 1000,
        answer_chars: 60_000,
    };
    let catalog = dir.path().join("catalog.ducklake").display().to_string();
    let data = dir.path().join("data/").display().to_string();
    Scratch {
        lake: Lake::open(&catalog, &data, limits).unwrap(),
        dir,
    }
}

impl Scratch {
    /// The rows of one read.
    pub async fn rows(&self, sql: &str) -> Vec<Row> {
        self.lake
            .read(Caller::new(), sql)
            .await
            .unwrap()
            .pop()
            .unwrap()
    }

    pub async fn read(&self, sql: &str) -> Result<Vec<Vec<Row>>, Error> {
        self.lake.read(Caller::new(), sql).await
    }

    pub async fn write(&self, actor: &str, reason: &str, sql: &str) -> Result<Answer, Error> {
        self.lake.write(actor, reason, sql).await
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
            "INSERT INTO gloss.schema_comment VALUES ('s', '{{\"source\": {{\"location\": \"here\", \"delivery\": \"full\"}}, \"owner\": \"p\"}}');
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
