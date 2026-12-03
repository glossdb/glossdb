//! The engine on a new lake. The schema `s`, the table `t` and its
//! columns carry no meaning.

use glossdb_engine::{Cell, Commit, Config, Engine, EngineError, Parsed, Piece, Session, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

/// A write from a closure: what it returns is committed as `a1` with the
/// message `r1`, unless it returns no SQL to commit.
struct Job<F>(F);

impl<F> Write for Job<F>
where
    F: FnMut(&Session) -> Result<bool, EngineError> + Send + 'static,
{
    type Output = Option<i64>;
    type Error = EngineError;

    fn run(&mut self, session: &Session) -> Result<Option<Commit>, EngineError> {
        Ok((self.0)(session)?.then(|| Commit {
            author: "a1".into(),
            message: "r1".into(),
            results_of: None,
        }))
    }

    fn finish(self, _: &Session, snapshot: Option<i64>) -> Option<i64> {
        snapshot
    }
}

/// One statement, committed as `a1` with the message `r1`.
struct Sql(&'static str);

impl Write for Sql {
    type Output = Option<i64>;
    type Error = EngineError;

    fn run(&mut self, session: &Session) -> Result<Option<Commit>, EngineError> {
        session.run(self.0)?;
        Ok(Some(Commit {
            author: "a1".into(),
            message: "r1".into(),
            results_of: None,
        }))
    }

    fn finish(self, _: &Session, snapshot: Option<i64>) -> Option<i64> {
        snapshot
    }
}

async fn run(engine: &Engine, sql: &'static str) -> Result<Option<i64>, EngineError> {
    engine.write(Sql(sql)).await
}

async fn cell(engine: &Engine, sql: &'static str) -> Option<String> {
    engine
        .read(move |s| s.text(sql, &[]))
        .await
        .expect("the read runs")
}

async fn lake(dir: &std::path::Path, config: impl FnOnce(&mut Config)) -> Engine {
    let mut settings = Config::directory(dir);
    config(&mut settings);
    let engine = Engine::open(settings).await.expect("the lake opens");
    run(&engine, "CREATE SCHEMA s").await.unwrap();
    run(&engine, "CREATE TABLE s.t AS SELECT 0 AS a, 0 AS n")
        .await
        .unwrap();
    engine
}

#[tokio::test]
async fn a_write_is_one_snapshot_with_its_author_and_message() {
    let dir = tempfile::tempdir().unwrap();
    let engine = lake(dir.path(), |_| {}).await;
    let before: i64 = cell(&engine, "SELECT max(snapshot_id) FROM lake.snapshots()")
        .await
        .unwrap()
        .parse()
        .unwrap();
    let snapshot = engine
        .write(Job(|s: &Session| {
            s.run("INSERT INTO s.t VALUES (1, 1)")?;
            s.run("UPDATE s.t SET n = 2 WHERE a = 1")?;
            s.run("COMMENT ON TABLE s.t IS 'c'")?;
            Ok(true)
        }))
        .await
        .unwrap();
    assert_eq!(snapshot, Some(before + 1));
    let recorded = engine
        .read(move |s| s.texts("SELECT author, commit_message FROM lake.snapshots() ORDER BY snapshot_id DESC LIMIT 1", &[]))
        .await
        .unwrap();
    assert_eq!(
        recorded,
        vec![vec![Some("a1".to_string()), Some("r1".to_string())]]
    );
    // a write that changes nothing, and one that commits nothing, add none
    assert_eq!(
        run(&engine, "UPDATE s.t SET n = 9 WHERE a = 77")
            .await
            .unwrap(),
        None
    );
    let nothing = engine
        .write(Job(|s: &Session| s.run("DELETE FROM s.t").map(|()| false)))
        .await
        .unwrap();
    assert_eq!(nothing, None);
    assert_eq!(
        cell(&engine, "SELECT count(*) FROM s.t").await.as_deref(),
        Some("2")
    );
}

#[tokio::test]
async fn a_write_that_fails_leaves_nothing_and_the_lake_keeps_working() {
    let dir = tempfile::tempdir().unwrap();
    let engine = lake(dir.path(), |_| {}).await;
    let failed = engine
        .write(Job(|s: &Session| {
            s.run("INSERT INTO s.t VALUES (1, 1)")?;
            s.run("INSERT INTO s.nowhere VALUES (1)")?;
            Ok(true)
        }))
        .await;
    assert!(matches!(failed, Err(EngineError::Refused(_))), "{failed:?}");
    assert_eq!(
        cell(&engine, "SELECT count(*) FROM s.t").await.as_deref(),
        Some("1")
    );
    assert!(
        run(&engine, "INSERT INTO s.t VALUES (2, 2)")
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn writes_run_one_after_the_other() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Arc::new(lake(dir.path(), |_| {}).await);
    // each write reads the highest number and stores the next: side by
    // side, two of them would store the same one
    let writes: Vec<_> = (0..24)
        .map(|_| {
            let engine = Arc::clone(&engine);
            tokio::spawn(async move {
                run(&engine, "INSERT INTO s.t SELECT max(a) + 1, 0 FROM s.t").await
            })
        })
        .collect();
    for write in writes {
        write.await.unwrap().unwrap();
    }
    assert_eq!(
        cell(
            &engine,
            "SELECT count(*) || ' ' || count(DISTINCT a) || ' ' || max(a) FROM s.t"
        )
        .await
        .as_deref(),
        Some("25 25 24")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_that_finds_the_queue_full_is_refused_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Arc::new(lake(dir.path(), |c| c.waiting_writes = 1).await);
    let slow = |engine: Arc<Engine>| {
        tokio::spawn(async move {
            engine
                .write(Job(|s: &Session| {
                    std::thread::sleep(Duration::from_millis(600));
                    s.run("INSERT INTO s.t VALUES (1, 1)").map(|()| true)
                }))
                .await
        })
    };
    let running = slow(Arc::clone(&engine));
    tokio::time::sleep(Duration::from_millis(150)).await;
    let waiting = slow(Arc::clone(&engine));
    tokio::time::sleep(Duration::from_millis(50)).await;
    let started = std::time::Instant::now();
    let refused = run(&engine, "INSERT INTO s.t VALUES (2, 2)").await;
    assert_eq!(refused, Err(EngineError::Busy));
    assert!(started.elapsed() < Duration::from_millis(100));
    // the two that were taken on both commit
    assert!(running.await.unwrap().unwrap().is_some());
    assert!(waiting.await.unwrap().unwrap().is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_past_the_deadline_is_stopped_and_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let engine = lake(dir.path(), |c| c.deadline = Duration::from_millis(300)).await;
    let started = std::time::Instant::now();
    let long = "SELECT count(*) FROM range(100000000000) r(i) WHERE hash(i) % 7 = 3";
    let read = engine.read(move |s| s.text(long, &[])).await;
    assert_eq!(read, Err(EngineError::Deadline));
    // a write is stopped inside its transaction: nothing of it is kept
    let write = engine
        .write(Job(move |s: &Session| {
            s.run("INSERT INTO s.t VALUES (7, 7)")?;
            s.run(long).map(|()| true)
        }))
        .await;
    assert_eq!(write, Err(EngineError::Deadline));
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(
        cell(&engine, "SELECT count(*) FROM s.t WHERE a = 7")
            .await
            .as_deref(),
        Some("0")
    );
    // the next write has its turn
    assert!(
        run(&engine, "INSERT INTO s.t VALUES (8, 8)")
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_read_whose_caller_has_gone_is_stopped_and_a_write_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Arc::new(lake(dir.path(), |c| c.readers = 1).await);
    let reading = tokio::spawn({
        let engine = Arc::clone(&engine);
        async move {
            let long = "SELECT count(*) FROM range(100000000000) r(i) WHERE hash(i) % 7 = 3";
            engine.read(move |s| s.text(long, &[])).await
        }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    reading.abort();
    // the one reading slot is free again long before the read would end
    let next = tokio::time::timeout(Duration::from_secs(20), async {
        cell(&engine, "SELECT 1").await
    })
    .await;
    assert_eq!(next, Ok(Some("1".to_string())));
    let writing = tokio::spawn({
        let engine = Arc::clone(&engine);
        async move {
            engine
                .write(Job(|s: &Session| {
                    std::thread::sleep(Duration::from_millis(400));
                    s.run("INSERT INTO s.t VALUES (9, 9)").map(|()| true)
                }))
                .await
        }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    writing.abort();
    // closing waits for the write that still runs
    engine.close().await;
    assert_eq!(
        engine.read(|s| s.text("SELECT 1", &[])).await,
        Err(EngineError::Stopped)
    );
    drop(engine);
    let again = Engine::open(Config::directory(dir.path())).await.unwrap();
    assert_eq!(
        cell(&again, "SELECT count(*) FROM s.t WHERE a = 9")
            .await
            .as_deref(),
        Some("1")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_that_panics_or_leaves_its_transaction_open_does_not_stop_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let engine = lake(dir.path(), |_| {}).await;
    let panicked = engine
        .write(Job(|s: &Session| {
            s.run("INSERT INTO s.t VALUES (3, 3)")?;
            panic!("a fault in the server's own code")
        }))
        .await;
    assert!(
        matches!(panicked, Err(EngineError::Refused(_))),
        "{panicked:?}"
    );
    // a transaction the write opened itself and never closed goes
    // with its connection
    let _ = engine
        .write(Job(|s: &Session| {
            s.run("COMMIT")?;
            s.run("BEGIN")?;
            s.run("INSERT INTO s.t VALUES (4, 4)")?;
            Err(EngineError::Refused("stops here".into()))
        }))
        .await;
    assert!(engine.answers().await);
    assert!(
        run(&engine, "INSERT INTO s.t VALUES (5, 5)")
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(
        cell(
            &engine,
            "SELECT string_agg(a::VARCHAR, ',' ORDER BY a) FROM s.t"
        )
        .await
        .as_deref(),
        Some("0,5")
    );
}

/// A write that changes row 0, while another writer of the lake changes
/// the same row first, in each of its first `times` runs.
struct Contested {
    engine: Arc<Engine>,
    runtime: tokio::runtime::Handle,
    times: u32,
    runs: Arc<AtomicU32>,
}

impl Write for Contested {
    type Output = Option<i64>;
    type Error = EngineError;

    fn run(&mut self, session: &Session) -> Result<Option<Commit>, EngineError> {
        let run = self.runs.fetch_add(1, Ordering::SeqCst);
        session.run("UPDATE s.t SET n = n + 1 WHERE a = 0")?;
        if run < self.times {
            // a reading connection writes: it stands for another process
            // that has the lake open
            let other = Arc::clone(&self.engine);
            self.runtime.block_on(async move {
                other
                    .read(|w| {
                        w.run("BEGIN")?;
                        w.run("UPDATE s.t SET n = n + 100 WHERE a = 0")?;
                        w.run("CALL lake.set_commit_message('other', 'r2')")?;
                        w.run("COMMIT")
                    })
                    .await
            })?;
        }
        Ok(Some(Commit {
            author: "a1".into(),
            message: "r1".into(),
            results_of: None,
        }))
    }

    fn finish(self, _: &Session, snapshot: Option<i64>) -> Option<i64> {
        snapshot
    }
}

fn contested(engine: &Arc<Engine>, times: u32) -> (Contested, Arc<AtomicU32>) {
    let runs = Arc::new(AtomicU32::new(0));
    let job = Contested {
        engine: Arc::clone(engine),
        runtime: tokio::runtime::Handle::current(),
        times,
        runs: Arc::clone(&runs),
    };
    (job, runs)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_commit_that_conflicts_with_another_writer_is_run_again() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Arc::new(lake(dir.path(), |_| {}).await);
    let (job, runs) = contested(&engine, 2);
    assert!(engine.write(job).await.unwrap().is_some());
    assert_eq!(runs.load(Ordering::SeqCst), 3);
    // both of the other writer's changes and this one, once
    assert_eq!(
        cell(&engine, "SELECT n FROM s.t WHERE a = 0")
            .await
            .as_deref(),
        Some("201")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn writes_that_keep_conflicting_pause_writing_for_a_while() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Arc::new(
        lake(dir.path(), |c| {
            c.retries = 1;
            c.pause_after = 2;
            c.pause = Duration::from_millis(400);
        })
        .await,
    );
    for _ in 0..2 {
        let (job, runs) = contested(&engine, u32::MAX);
        let gave_up = engine.write(job).await;
        assert!(
            matches!(gave_up, Err(EngineError::Conflict(_))),
            "{gave_up:?}"
        );
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }
    assert_eq!(
        run(&engine, "INSERT INTO s.t VALUES (5, 5)").await,
        Err(EngineError::Paused)
    );
    tokio::time::sleep(Duration::from_millis(450)).await;
    assert!(
        run(&engine, "INSERT INTO s.t VALUES (5, 5)")
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn the_engine_splits_a_text_into_its_statements() {
    let dir = tempfile::tempdir().unwrap();
    let engine = lake(dir.path(), |_| {}).await;
    let pieces = engine
        .read(|s| s.pieces("SELECT ';' AS a; -- a note; with a semicolon\n UPDATE s.t SET n = 1; WITH x AS (SELECT 1) SELECT * FROM x"))
        .await
        .unwrap();
    assert_eq!(
        pieces.iter().map(|p: &Piece| p.parsed).collect::<Vec<_>>(),
        vec![Parsed::Select, Parsed::Update, Parsed::Select]
    );
    assert!(
        pieces[1].text.contains("UPDATE s.t SET n = 1"),
        "{:?}",
        pieces[1].text
    );
    let unparsed: Result<Vec<Piece>, EngineError> = engine.read(|s| s.pieces("SELEC 1")).await;
    assert!(matches!(unparsed, Err(EngineError::Refused(_))));
}

#[tokio::test]
async fn the_parser_names_each_kind_of_statement() {
    let dir = tempfile::tempdir().unwrap();
    let engine = lake(dir.path(), |_| {}).await;
    for (sql, parsed) in [
        ("SELECT 1", Parsed::Select),
        ("DESCRIBE s.t", Parsed::Select),
        ("SHOW TABLES", Parsed::Select),
        ("SUMMARIZE s.t", Parsed::Select),
        ("INSERT INTO s.t VALUES (1)", Parsed::Insert),
        ("DELETE FROM s.t", Parsed::Delete),
        ("TRUNCATE s.t", Parsed::Delete),
        (
            "MERGE INTO s.t USING s.u ON true WHEN MATCHED THEN DELETE",
            Parsed::Merge,
        ),
        ("CREATE SCHEMA q", Parsed::Create),
        ("CREATE TABLE s.k AS SELECT 1", Parsed::Create),
        ("CREATE VIEW s.v AS SELECT 1", Parsed::Create),
        ("CREATE MACRO s.m(a) AS a + 1", Parsed::Create),
        ("COMMENT ON TABLE s.t IS 'x'", Parsed::Alter),
        ("ALTER TABLE s.t ADD COLUMN z INTEGER", Parsed::Alter),
        ("DROP TABLE s.t", Parsed::Drop),
        ("USE lake.s", Parsed::Set),
        ("SET threads = 2", Parsed::Set),
        ("RESET threads", Parsed::Set),
        ("BEGIN", Parsed::Transaction),
        ("COMMIT", Parsed::Transaction),
        ("PRAGMA table_info('s.t')", Parsed::Pragma),
        ("CALL lake.set_option('x', 1)", Parsed::Call),
        ("COPY s.t TO 'x.csv'", Parsed::Copy),
        ("COPY s.t FROM 'x.csv'", Parsed::Copy),
        ("ATTACH ':memory:' AS x", Parsed::Attach),
        ("DETACH x", Parsed::Detach),
        ("INSTALL json", Parsed::Load),
        ("LOAD json", Parsed::Load),
        ("EXPORT DATABASE 'x'", Parsed::Export),
        ("EXPLAIN SELECT 1", Parsed::Explain),
        ("PREPARE p AS SELECT 1", Parsed::Prepare),
        ("EXECUTE p", Parsed::Execute),
        ("CHECKPOINT", Parsed::Call),
        ("VACUUM", Parsed::Other("VACUUM")),
    ] {
        let pieces = engine
            .read(move |s| s.pieces(sql))
            .await
            .unwrap_or_else(|e: EngineError| panic!("{sql}: {e}"));
        assert_eq!(pieces[0].parsed, parsed, "{sql}");
    }
}

#[tokio::test]
async fn a_lake_opened_again_keeps_its_snapshots_and_asks_for_who_and_why() {
    let dir = tempfile::tempdir().unwrap();
    let before = {
        let engine = lake(dir.path(), |_| {}).await;
        cell(&engine, "SELECT max(snapshot_id) FROM lake.snapshots()").await
    };
    let engine = Engine::open(Config::directory(dir.path())).await.unwrap();
    assert_eq!(
        cell(&engine, "SELECT max(snapshot_id) FROM lake.snapshots()").await,
        before
    );
    // a commit that does not say who and why is the lake's to refuse
    let unsigned: Result<(), EngineError> = engine
        .read(|s| s.run("INSERT INTO s.t VALUES (8, 8)"))
        .await;
    assert!(unsigned.is_err());
}

#[tokio::test]
async fn a_read_ends_at_the_rows_asked_for_and_gives_each_value_by_its_type() {
    let dir = tempfile::tempdir().unwrap();
    let engine = lake(dir.path(), |c| c.deadline = Duration::from_secs(20)).await;
    // a read of a billion rows is ended after the rows asked for: it
    // answers long before the deadline, and says there were more
    let cut = engine
        .read(|s| s.rows("SELECT i FROM range(1000000000) r(i)", 3))
        .await
        .unwrap();
    assert_eq!(cut.rows.len(), 3);
    assert!(cut.truncated);
    assert_eq!(cut.columns, vec![("i".to_string(), "BIGINT".to_string())]);
    // the connection reads on after a read that was ended
    let whole = engine
        .read(|s| {
            s.rows("SELECT 1", 1)?;
            s.rows("SELECT i FROM range(3) r(i)", 3)
        })
        .await
        .unwrap();
    assert_eq!(whole.rows.len(), 3);
    assert!(!whole.truncated);

    let typed = engine
        .read(|s| {
            s.rows(
                "SELECT 7::INTEGER, 2.50::DECIMAL(12,2), true, 'x', NULL::INTEGER, [1, 2], \
                        {'a': 1, 'b': 'y'}, MAP {'k': 5, 'l': 6}, DATE '2026-01-02', \
                        'nan'::DOUBLE, 170141183460469231731687303715884105727::HUGEINT",
                10,
            )
        })
        .await
        .unwrap();
    let text = |t: &str| Cell::Text(t.to_string());
    assert_eq!(
        typed.rows,
        vec![vec![
            Cell::Int(7),
            Cell::Float(2.5),
            Cell::Bool(true),
            text("x"),
            Cell::Null,
            Cell::List(vec![Cell::Int(1), Cell::Int(2)]),
            Cell::Fields(vec![("a".into(), Cell::Int(1)), ("b".into(), text("y"))]),
            Cell::Pairs(vec![(text("k"), Cell::Int(5)), (text("l"), Cell::Int(6))]),
            text("2026-01-02"),
            text("nan"),
            text("170141183460469231731687303715884105727"),
        ]]
    );
    // a read without rows still names its columns
    let empty = engine
        .read(|s| s.rows("SELECT 1 AS a, 'x' AS b WHERE false", 10))
        .await
        .unwrap();
    assert_eq!(empty.rows.len(), 0);
    assert_eq!(empty.columns.len(), 2);
}
