//! What glossdb adds to the lake. An agent writes the DuckDB SQL it
//! knows; this crate makes each change carry who and why, keeps each
//! assumption as a stated fact, knows what is in each column, and keeps
//! the results of kept queries up to date.
//!
//! A call is one transaction and one snapshot ([`call`]). What a
//! statement is and reads comes from the engine: its parser and the
//! plan it binds ([`admit`]). Nothing here reads a statement's text.
//!
//! - [`ledger`]: the schema `gloss`, where the server and its callers
//!   write.
//! - [`facts`]: a comment is a JSON object of stated facts, checked and
//!   written to the ledger.
//! - [`lineage`]: what flows into each column, from the bound plan.
//! - [`contract`]: a data contract as stated facts on a schema, its
//!   tables and their columns, and the reads on them.
//! - [`quality`]: the reads on the lake's own records that a new lake
//!   starts with, in the schema `quality`.
//! - [`kept`] and [`results`]: a view whose comment says what the server
//!   keeps of its result (a table, a check's count, a measure's numbers),
//!   brought up to date in the call that changed something it reads.

#![warn(clippy::unwrap_used)]

pub mod actor;
pub mod admit;
pub mod call;
pub mod catalog;
pub mod contract;
pub mod facts;
pub mod kept;
pub mod ledger;
pub mod lineage;
pub mod quality;
pub mod refusal;
pub mod results;
pub mod subject;

use std::path::Path;

use glossdb_engine::{Commit, Engine, EngineError, LAKE, Session, Write};

pub use actor::{Actor, ActorKind, Caller};
pub use call::{Called, Moved, Outcome, TableChange};
pub use glossdb_engine::{arrow, rows_as_text};
pub use ledger::LEDGER;
pub use refusal::Refusal;
pub use results::{Brought, Check};
pub use subject::Subject;

/// Rows of a read an interface ships unless it says otherwise.
pub const DEFAULT_ROW_CAP: usize = 200;

/// Where the lake is, and how much a call may take.
#[derive(Debug, Clone)]
pub struct Config {
    pub engine: glossdb_engine::Config,
    pub row_cap: usize,
}

impl Config {
    /// One directory that holds the catalog and the lake's files.
    pub fn directory(workspace: &Path) -> Config {
        Config {
            engine: glossdb_engine::Config::directory(workspace),
            row_cap: DEFAULT_ROW_CAP,
        }
    }
}

/// The ledger, made on a lake that does not hold it yet. Answers
/// whether it made it.
#[derive(Default)]
struct Setup {
    made: bool,
}

impl Write for Setup {
    type Output = bool;
    type Error = EngineError;

    fn run(&mut self, session: &Session) -> Result<Option<Commit>, EngineError> {
        session.run(&format!("USE {LAKE}"))?;
        if ledger::present(session)? {
            return Ok(None);
        }
        ledger::create(session)?;
        self.made = true;
        Ok(Some(Commit {
            author: "glossdb".to_string(),
            message: "the ledger".to_string(),
        }))
    }

    fn finish(self, _: &Session, _: Option<i64>) -> bool {
        self.made
    }
}

/// The lake, open.
#[derive(Debug)]
pub struct Lake {
    engine: Engine,
    row_cap: usize,
}

impl Lake {
    /// Open the lake; a lake that does not hold the ledger gets it, and
    /// the reads of [`quality`] with it.
    pub async fn open(config: Config) -> Result<Lake, Refusal> {
        let engine = Engine::open(config.engine).await?;
        let new = engine.write(Setup::default()).await?;
        let lake = Lake {
            engine,
            row_cap: config.row_cap,
        };
        if new {
            let server = Actor {
                kind: ActorKind::Server,
                id: "glossdb".to_string(),
            };
            lake.call(
                server.clone(),
                None,
                quality::STATED,
                Some(quality::STATED_REASON),
            )
            .await?;
            lake.call(
                server.clone(),
                None,
                contract::READS,
                Some(contract::REASON),
            )
            .await?;
            lake.call(server, None, quality::READS, Some(quality::REASON))
                .await?;
        }
        Ok(lake)
    }

    pub fn row_cap(&self) -> usize {
        self.row_cap
    }

    /// The lake's schemas beside the server's own.
    pub async fn schemas(&self) -> Result<Vec<String>, Refusal> {
        self.engine
            .read(|session| {
                Ok(session
                    .texts(
                        &format!(
                            "SELECT schema_name FROM {LAKE}.{LEDGER}.catalog_schemas WHERE part IS NULL \
                             AND schema_name NOT IN ('main', '{LEDGER}') ORDER BY 1"
                        ),
                        &[],
                    )?
                    .into_iter()
                    .filter_map(|r| r.into_iter().next().flatten())
                    .collect())
            })
            .await
    }

    /// One call: its statements in one transaction, as `actor`, with
    /// names looked up in `schema` where one is given. A call whose
    /// statements all read runs beside the writer; one that writes
    /// carries `reason`, waits its turn and adds one snapshot.
    pub async fn call(
        &self,
        actor: Actor,
        schema: Option<&str>,
        statements: &str,
        reason: Option<&str>,
    ) -> Result<Called, Refusal> {
        let schema = schema.map(str::to_string);
        let statements = statements.to_string();
        let cap = self.row_cap;
        let read = self
            .engine
            .read({
                let (actor, schema, statements) =
                    (actor.clone(), schema.clone(), statements.clone());
                move |session| call::read(session, &actor, schema.as_deref(), &statements, cap)
            })
            .await?;
        if let Some(called) = read {
            return Ok(called);
        }
        let reason = reason
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_string);
        self.engine
            .write(call::Call::new(actor, schema, statements, reason, cap))
            .await
    }
}
