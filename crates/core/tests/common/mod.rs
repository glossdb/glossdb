//! What the tests share: a lake in a temporary folder and a source with one file.
#![allow(dead_code)]

use std::time::Duration;

use glossdb_core::{Answer, Lake};
use glossdb_engine::{Caller, Error, Limits, Row};

pub struct Scratch {
    pub lake: Lake,
    pub dir: tempfile::TempDir,
}

/// The limits of a test's server, with the seconds a call may take.
pub fn limits(deadline: u64) -> Limits {
    Limits {
        connections: 4,
        wait: Duration::from_secs(5),
        deadline: Duration::from_secs(deadline),
        answer_rows: 1000,
        answer_chars: 60_000,
    }
}

/// Where a lake in this folder has its catalog and its data.
pub fn paths(dir: &tempfile::TempDir) -> (String, String) {
    (
        dir.path().join("catalog.ducklake").display().to_string(),
        dir.path().join("data/").display().to_string(),
    )
}

pub fn lake() -> Scratch {
    lake_with(limits(120))
}

pub fn lake_with(limits: Limits) -> Scratch {
    let dir = tempfile::tempdir().unwrap();
    let (catalog, data) = paths(&dir);
    Scratch {
        lake: Lake::open(&glossdb_engine::attach(&catalog, &data), limits).unwrap(),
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
        self.source_of("s", "t", "full", &["k"], "k,n,v\n1,a,0.2\n2,b,\n3,c,0.1\n")
            .await
    }

    /// A delivery for `s.t`: its file as it is now, and a load asked for.
    pub async fn load(&self, text: &str) -> Answer {
        self.deliver("s", "t", text).await
    }

    /// A source whose file `<table>.csv` fills `<schema>.<table>` by the key, as a delivery of the kind named,
    /// loaded once. Without a key none is stated.
    pub async fn source_of(
        &self,
        schema: &str,
        table: &str,
        delivery: &str,
        key: &[&str],
        text: &str,
    ) -> Answer {
        let file = self.file(&format!("{table}.csv"), text);
        let key = match key {
            [] => String::new(),
            names => format!(", \"key\": [\"{}\"]", names.join("\", \"")),
        };
        self.write("agent:a", "a source is set up", &format!(
            "CREATE SCHEMA {schema};
             INSERT INTO {schema}._gloss.schema_comment VALUES ('{{\"source\": {{\"location\": \"here\", \"delivery\": \"{delivery}\"}}, \"owner\": \"p\"}}');
             CREATE SCHEMA {schema}._build; CREATE SCHEMA {schema}._checks;
             CREATE VIEW {schema}._build.{table} AS FROM read_csv('{file}');
             COMMENT ON VIEW {schema}._build.{table} IS '{{\"table\": [\"{schema}\", \"{table}\"]{key}}}';
             INSERT INTO {schema}._gloss.load VALUES ('first')")).await.unwrap()
    }

    /// A delivery for `<schema>.<table>`: its file as it is now, and a load asked for by a person.
    pub async fn deliver(&self, schema: &str, table: &str, text: &str) -> Answer {
        self.file(&format!("{table}.csv"), text);
        self.write(
            "person:p",
            "a delivery",
            &format!("INSERT INTO {schema}._gloss.load VALUES ('again')"),
        )
        .await
        .unwrap()
    }
}
