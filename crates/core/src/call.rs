//! A call: its statements in one transaction, one snapshot. The stages
//! in order: analyse and admit each statement before it runs, execute
//! it, derive facts and lineage from what the call changed, validate the
//! state it leaves, bring the kept results up to date, commit, answer.

use std::collections::{BTreeMap, BTreeSet};

use glossdb_engine::arrow::array::RecordBatch;
use glossdb_engine::arrow::datatypes::SchemaRef;
use glossdb_engine::{Commit, LAKE, Parsed, Session, Write, quote_name, quote_text};
use glossdb_plan::{Entry, Kind, Name, Relation, Statement};

use crate::actor::Actor;
use crate::admit::{Analysed, admit, analyse};
use crate::catalog::{self, Object};
use crate::facts;
use crate::kept::{self, Kept};
use crate::ledger::LEDGER;
use crate::lineage::{self, Edge, From, Graph, Role};
use crate::refusal::{Refusal, refused};
use crate::results::{self, Brought, Changed, Check};
use crate::subject::Subject;

/// A call's statements, one by one. The engine takes no comment on a
/// schema and says nothing of such a statement but that; the refusal
/// says where the comment goes.
fn pieces(session: &Session, statements: &str) -> Result<Vec<glossdb_engine::Piece>, Refusal> {
    session.pieces(statements).map_err(|e| {
        if e.to_string().contains("comments to schemas") {
            refused(
                "schema_comment",
                format!(
                    "the engine takes no comment on a schema. Write it as a row, and it is the \
                     schema's comment: INSERT INTO {LEDGER}.schema_comment (schema_name, comment) \
                     VALUES ('<schema>', '{{\"<property>\": <value>, \"reason\": \"<why>\"}}'). \
                     A row replaces the one before it, so it carries all its keys."
                ),
            )
        } else {
            e.into()
        }
    })
}

/// What one statement produced.
#[derive(Debug)]
pub enum Outcome {
    Done(String),
    Rows {
        schema: SchemaRef,
        batches: Vec<RecordBatch>,
        truncated: bool,
    },
}

/// One measure that differs from the one before it.
#[derive(Debug, Clone, PartialEq)]
pub struct Moved {
    /// `schema.table` or `schema.table.column`
    pub subject: String,
    pub measure: String,
    /// The part of the subject the number is about; empty for the whole.
    pub part: String,
    pub before: Option<f64>,
    pub now: Option<f64>,
}

/// What a call's snapshot changed in one table, from the lake's change
/// feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableChange {
    /// `schema.table`
    pub table: String,
    pub inserted: u64,
    pub deleted: u64,
    pub updated: u64,
    /// Per column, the updated rows whose value in it changed.
    pub values: Vec<(String, u64)>,
}

/// What a call left behind.
#[derive(Debug, Default)]
pub struct Called {
    pub outcomes: Vec<Outcome>,
    /// Whether the call changed the lake; a call that only read did not.
    pub wrote: bool,
    /// The snapshot the call committed; none for a call that only read.
    pub snapshot: Option<i64>,
    /// Facts the call stated or withdrew, as rows of the ledger.
    pub stated: usize,
    /// Comments the call would have lost by replacing a table or a view,
    /// and that were put back.
    pub carried_over: usize,
    /// The kept tables the call brought up to date.
    pub brought: Vec<Brought>,
    /// The checks the call ran: those that read something it changed.
    pub checks: Vec<Check>,
    /// Why the checks and measures of this write are not stored, where
    /// they are not: the write itself is.
    pub unmeasured: Option<String>,
    /// Of all checks of the lake as the call leaves it: how many are not
    /// green, and how many are green and tested by nobody.
    pub checks_not_green: u64,
    pub checks_green_untested: u64,
    /// The measures that differ from the one before.
    pub moved: Vec<Moved>,
    /// What the snapshot changed, table by table.
    pub changed: Vec<TableChange>,
}

/// The lake, or one schema of it, as where names are looked up.
fn enter(session: &Session, schema: Option<&str>) -> Result<(), Refusal> {
    match schema {
        Some(schema) => session
            .run(&format!("USE {LAKE}.{}", Subject::schema_sql(schema)))
            .map_err(|_| {
                refused(
                    "unknown_schema",
                    format!("no schema `{schema}` in the lake"),
                )
            }),
        None => Ok(session.run(&format!("USE {LAKE}"))?),
    }
}

/// Cut `batches` at `cap` rows; says whether it cut.
fn cut(batches: Vec<RecordBatch>, cap: usize) -> (Vec<RecordBatch>, bool) {
    let mut kept = Vec::new();
    let mut shipped = 0usize;
    let mut truncated = false;
    for batch in batches {
        if shipped >= cap {
            truncated |= batch.num_rows() > 0;
            continue;
        }
        let room = cap - shipped;
        if batch.num_rows() > room {
            kept.push(batch.slice(0, room));
            shipped += room;
            truncated = true;
        } else {
            shipped += batch.num_rows();
            kept.push(batch);
        }
    }
    (kept, truncated)
}

fn written(name: &Name) -> String {
    let parts: Vec<&str> = [name.schema.as_str(), name.object.as_str()]
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect();
    parts.join(".")
}

/// What a statement that returns no rows of a query did, in a few words.
fn label(kind: &Kind) -> String {
    match kind {
        Kind::Insert(name) => format!("INSERT INTO {}", written(name)),
        Kind::Update(name) => format!("UPDATE {}", written(name)),
        Kind::Delete(name) => format!("DELETE FROM {}", written(name)),
        Kind::Merge(name) => format!("MERGE INTO {}", written(name)),
        Kind::CreateTable(name) => format!("CREATE TABLE {}", written(name)),
        Kind::CreateView(name) => format!("CREATE VIEW {}", written(name)),
        Kind::CreateSchema(name) => format!("CREATE SCHEMA {}", written(name)),
        Kind::CreateMacro(name) => format!("CREATE MACRO {}", written(name)),
        Kind::Drop { name, .. } => format!("DROP {}", written(name)),
        Kind::Comment { name, column, .. } => match column {
            Some(column) => format!("COMMENT ON {}.{column}", written(name)),
            None => format!("COMMENT ON {}", written(name)),
        },
        Kind::Alter(name) => format!("ALTER {}", written(name)),
        Kind::Set(_) => "USE".to_string(),
        Kind::Query | Kind::Other(_) => String::new(),
    }
}

/// The stage "execute": one statement, run. A query answers rows under
/// the cap, anything else what it did.
fn execute(session: &Session, analysed: &Analysed, cap: usize) -> Result<Outcome, Refusal> {
    let rows = session.rows(&analysed.text, &[])?;
    if analysed.statement.kind == Kind::Query {
        let (batches, truncated) = cut(rows.batches, cap);
        return Ok(Outcome::Rows {
            schema: rows.schema,
            batches,
            truncated,
        });
    }
    // a write answers a count where the engine gives one
    let count = glossdb_engine::rows_as_text(&rows.batches)
        .first()
        .filter(|r| r.len() == 1)
        .and_then(|r| r[0].clone());
    let head = label(&analysed.statement.kind);
    Ok(Outcome::Done(match count {
        Some(n) if n.parse::<u64>().is_ok() => format!("{head}: {n} rows"),
        _ => head,
    }))
}

fn at(index: usize, total: usize, source: Refusal) -> Refusal {
    if total == 1 {
        source
    } else {
        Refusal::Statement {
            index: index + 1,
            total,
            source: Box::new(source),
        }
    }
}

/// What a view's query names as written.
struct Written {
    /// The tables, views, files and table functions it reads from.
    names: Vec<Relation>,
    /// The functions it calls, each with the schema it names.
    calls: Vec<(String, String)>,
    /// The schema a name without one was looked up in.
    schema: String,
}

/// What the statements of a call did, as far as the later stages ask.
#[derive(Default)]
struct Effects {
    /// Tables whose rows a statement changed.
    written: BTreeSet<Subject>,
    /// Tables and views a statement created, replaced, altered or
    /// dropped.
    reshaped: BTreeSet<Subject>,
    /// Views a statement created, each with what its query names.
    views: BTreeMap<Subject, Written>,
    /// Tables a statement dropped.
    dropped: BTreeSet<Subject>,
    /// Tables a statement filled, each with the edges of the rows it
    /// wrote and whether the table was made by it.
    filled: Vec<(Subject, BTreeSet<Edge>, bool)>,
    /// A macro was created or dropped: a view that calls one may have
    /// changed.
    macros: bool,
}

impl Effects {
    fn fill(
        &mut self,
        session: &Session,
        table: &Subject,
        statement: &Statement,
        made: bool,
    ) -> Result<(), Refusal> {
        if table.schema != LEDGER {
            let columns = catalog::columns(session, table)?;
            self.filled.push((
                table.clone(),
                lineage::of_rows(table, &columns, statement),
                made,
            ));
        }
        Ok(())
    }

    /// Take note of a statement that ran.
    fn note(&mut self, session: &Session, statement: &Statement) -> Result<(), Refusal> {
        let object = |name: &Name| Subject::object(&name.schema, &name.object);
        match &statement.kind {
            Kind::Insert(name) => {
                self.written.insert(object(name));
                self.fill(session, &object(name), statement, false)?;
            }
            Kind::Update(name) | Kind::Delete(name) | Kind::Merge(name) => {
                self.written.insert(object(name));
            }
            Kind::CreateTable(name) => {
                self.written.insert(object(name));
                self.reshaped.insert(object(name));
                self.fill(session, &object(name), statement, true)?;
            }
            Kind::CreateView(name) => {
                self.reshaped.insert(object(name));
                self.views.insert(
                    object(name),
                    Written {
                        names: statement.names.clone(),
                        calls: statement.calls.clone(),
                        schema: catalog::current_schema(session)?,
                    },
                );
            }
            Kind::Alter(name) => {
                self.reshaped.insert(object(name));
            }
            Kind::Drop { entry, name } => match entry {
                Entry::Table | Entry::View => {
                    self.reshaped.insert(object(name));
                    if *entry == Entry::Table {
                        self.dropped.insert(object(name));
                    }
                }
                Entry::Macro => self.macros = true,
                Entry::Schema | Entry::Other => {}
            },
            Kind::CreateMacro(_) => self.macros = true,
            Kind::CreateSchema(_)
            | Kind::Comment { .. }
            | Kind::Set(_)
            | Kind::Query
            | Kind::Other(_) => {}
        }
        Ok(())
    }
}

/// A comment that makes a view a kept table takes effect at once: the
/// table is there for the statements that follow in the same call.
/// Answers the table where the statement created one.
fn keep_at_once(session: &Session, statement: &Statement) -> Result<Option<Subject>, Refusal> {
    let Kind::Comment {
        entry: Entry::View,
        name,
        column: None,
    } = &statement.kind
    else {
        return Ok(None);
    };
    let view = Subject::object(&name.schema, &name.object);
    let objects = catalog::objects(session)?;
    let comments = catalog::comments(session)?;
    let Some(comment) = comments.get(&view) else {
        return Ok(None);
    };
    let one = kept::kept(&BTreeMap::from([(view.clone(), comment.clone())]), &objects)?;
    let Some(kept::Keeps::Table { table, key, .. }) = one.first().map(|k| &k.keeps) else {
        return Ok(None);
    };
    if objects.contains_key(table) {
        return Ok(None);
    }
    results::bring(session, &view, table, key, false)?;
    Ok(Some(table.clone()))
}

/// The edges a statement left on a table, without those the ledger
/// holds already.
fn store_new(session: &Session, table: &Subject, edges: BTreeSet<Edge>) -> Result<(), Refusal> {
    let held: BTreeSet<lineage::Stored> = session
        .texts(
            &format!(
                "SELECT subject, role, source_kind, source, source_key FROM {LAKE}.{LEDGER}.lineage \
                 WHERE query IS NULL AND schema_name = $schema AND object_name = $object"
            ),
            &[
                ("schema", &table.schema),
                ("object", table.object.as_deref().unwrap_or("")),
            ],
        )?
        .into_iter()
        .filter_map(|row| match row.as_slice() {
            [Some(subject), Some(role), Some(kind), source, key] => Some((
                subject.clone(),
                role.clone(),
                kind.clone(),
                source.clone(),
                key.clone(),
            )),
            _ => None,
        })
        .collect();
    let new: BTreeSet<Edge> = edges
        .into_iter()
        .filter(|edge| !held.contains(&lineage::stored(edge)))
        .collect();
    lineage::store(session, &new, None)
}

/// The stage "derive", for lineage: the ledger's edges made those of
/// the state the call leaves. Answers the views whose result may have
/// changed: those whose lineage was derived again, and those that read
/// the catalog the call changed.
fn derive_lineage(
    session: &Session,
    effects: Effects,
    before: &Graph,
    objects: &BTreeMap<Subject, Object>,
    kept: &[Kept],
    commented: &BTreeSet<Subject>,
) -> Result<BTreeSet<Subject>, Refusal> {
    let is_view = |s: &Subject| objects.get(s).is_some_and(|o| o.view);
    let mut stale: BTreeSet<Subject> = effects.views.keys().cloned().collect();
    stale.extend(commented.iter().cloned());
    if effects.macros {
        // which macro a macro calls is not known: every view that calls
        // one counts
        let calling = before
            .views
            .iter()
            .filter(|(_, reads)| !reads.macros.is_empty());
        stale.extend(calling.map(|(view, _)| view.clone()));
    }
    // a view that reads something reshaped, or a view that changed,
    // reads something else now, and so does a view that reads it
    let downstream = |mut of: BTreeSet<Subject>| {
        loop {
            let more: Vec<Subject> = before
                .views
                .iter()
                .filter(|(view, reads)| {
                    !of.contains(*view)
                        && (reads
                            .views
                            .iter()
                            .any(|v| of.contains(v) || effects.reshaped.contains(v))
                            || reads.objects.iter().any(|o| effects.reshaped.contains(o))
                            || (reads.unread && !effects.reshaped.is_empty()))
                })
                .map(|(view, _)| view.clone())
                .collect();
            if more.is_empty() {
                break;
            }
            of.extend(more);
        }
        of.retain(is_view);
        of
    };
    let stale = downstream(stale);
    // a view that reads the catalog returns other rows once the catalog
    // changed, and so does a view that reads it: their results are due.
    // What they read is what it was, so their lineage stands.
    let mut due = stale.clone();
    if effects.macros || !effects.reshaped.is_empty() || !commented.is_empty() {
        let reading = before.views.iter().filter(|(_, reads)| reads.catalog);
        due.extend(reading.map(|(view, _)| view.clone()));
    }
    let due = downstream(due);
    for view in before.views.keys().filter(|v| !is_view(v)) {
        lineage::forget_view(session, view, false)?;
    }
    let gone = before.filled.iter().filter(|t| !objects.contains_key(*t));
    for table in gone.chain(&effects.dropped) {
        lineage::forget_table(session, table)?;
    }
    let macros = catalog::macros(session)?;
    let tables: BTreeMap<&Subject, &Subject> = kept
        .iter()
        .filter_map(|k| k.table().map(|t| (&k.view, t)))
        .collect();
    for view in &stale {
        let named = match effects.views.get(view) {
            Some(written) => lineage::of_names(
                view,
                &written.names,
                &written.calls,
                objects,
                &macros,
                &written.schema,
            ),
            // its query is the one it had: what it names is in the ledger
            None => before.views.get(view).map_or_else(BTreeSet::new, |reads| {
                let views = reads.views.iter().cloned().map(From::View);
                let files = reads.files.iter().cloned().map(From::File);
                let macros = reads.macros.iter().cloned().map(From::Macro);
                views
                    .chain(files)
                    .chain(macros)
                    .map(|from| Edge {
                        subject: view.clone(),
                        role: Role::Value,
                        from,
                    })
                    .collect()
            }),
        };
        let output = tables.get(view).copied().unwrap_or(view);
        let mut edges = lineage::of_view(session, view, output)?;
        // the plan of a view over a file cannot be had: its file says
        // what it reads
        if named.iter().any(|e| matches!(e.from, From::File(_))) {
            edges.retain(|e| !matches!(e.from, From::Unread(_)));
        }
        if output != view {
            edges.insert(Edge {
                subject: output.clone(),
                role: Role::Rows,
                from: From::Query(view.clone()),
            });
        }
        edges.extend(named);
        lineage::forget_view(session, view, false)?;
        lineage::store(session, &edges, Some(view))?;
    }
    for (table, edges, made) in effects.filled {
        if !objects.contains_key(&table) {
            continue;
        }
        if made {
            lineage::forget_table(session, &table)?;
        }
        store_new(session, &table, edges)?;
    }
    Ok(due)
}

/// The loads this call asks for: the rows it wrote to `gloss.load`.
fn asked(session: &Session, kept: &[Kept]) -> Result<BTreeSet<Subject>, Refusal> {
    let rows = session.texts(
        &format!("SELECT query FROM {LAKE}.{LEDGER}.load WHERE stated_at IS NULL"),
        &[],
    )?;
    let mut out = BTreeSet::new();
    for named in rows.into_iter().filter_map(|r| r.into_iter().next()) {
        let named = named.unwrap_or_default();
        let load = Subject::parse(&named).filter(|view| {
            kept.iter().any(|k| {
                k.view == *view
                    && matches!(
                        &k.keeps,
                        kept::Keeps::Table {
                            source: Some(_),
                            ..
                        }
                    )
            })
        });
        let Some(load) = load else {
            return Err(refused(
                "unknown_load",
                format!(
                    "gloss.load names `{named}` under `query`, and no view of that name carries \
                     `load`. It names the view of a load, as `<schema>.<view>`."
                ),
            ));
        };
        out.insert(load);
    }
    Ok(out)
}

/// How long each stage of a write takes, for the log.
struct Clock(std::time::Instant);

impl Default for Clock {
    fn default() -> Clock {
        Clock(std::time::Instant::now())
    }
}

impl Clock {
    fn lap(&mut self, stage: &str) {
        tracing::debug!(
            stage,
            ms = self.0.elapsed().as_millis() as u64,
            "a stage of a write"
        );
        self.0 = std::time::Instant::now();
    }
}

/// What the run of a call hands to its answer.
struct Ran {
    outcomes: Vec<Outcome>,
    stated: usize,
    carried_over: usize,
    brought: Vec<results::Brought>,
    /// What the stage "measure" works from, after the commit.
    kept: Vec<Kept>,
    graph: Graph,
    changed: Changed,
    rejected: Vec<results::Measurement>,
    /// The tables whose change feed the answer reads.
    touched: BTreeSet<Subject>,
}

/// One call that writes, as the engine runs it.
pub(crate) struct Call {
    pub actor: Actor,
    pub schema: Option<String>,
    pub statements: String,
    pub reason: Option<String>,
    pub cap: usize,
    ran: Option<Ran>,
}

impl Call {
    pub fn new(
        actor: Actor,
        schema: Option<String>,
        statements: String,
        reason: Option<String>,
        cap: usize,
    ) -> Call {
        Call {
            actor,
            schema,
            statements,
            reason,
            cap,
            ran: None,
        }
    }

    fn stages(&mut self, session: &Session, reason: &str) -> Result<Ran, Refusal> {
        let mut clock = Clock::default();
        enter(session, self.schema.as_deref())?;
        let pieces = pieces(session, &self.statements)?;
        let seen = session.snapshot()?;
        let comments = catalog::comments(session)?;
        let made = catalog::objects(session)?;
        let before = Graph::load(session)?;
        let mut results: BTreeSet<Subject> = kept::kept(&comments, &made)
            .unwrap_or_default()
            .iter()
            .filter_map(|k| k.table().cloned())
            .collect();
        let mut kept_here = BTreeSet::new();
        clock.lap("read the catalog and the lineage");

        // analyse, admit, execute: one statement after the other, since
        // a later one may read what an earlier one made
        let mut effects = Effects::default();
        let mut outcomes = Vec::new();
        for (i, piece) in pieces.iter().enumerate() {
            let one = analyse(session, piece)
                .and_then(|analysed| {
                    admit(&self.actor, &analysed, &results)?;
                    let outcome = execute(session, &analysed, self.cap)?;
                    effects.note(session, &analysed.statement)?;
                    if let Some(table) = keep_at_once(session, &analysed.statement)? {
                        results.insert(table.clone());
                        kept_here.insert(table);
                    }
                    Ok(outcome)
                })
                .map_err(|e| at(i, pieces.len(), e))?;
            outcomes.push(one);
        }

        clock.lap("analyse, admit, execute");
        // derive
        let carried_over = facts::carry_over(session, &comments, &made)?;
        let after = catalog::comments(session)?;
        let objects = catalog::objects(session)?;
        let kept = kept::kept(&after, &objects)?;
        let asked = asked(session, &kept)?;
        facts::stamp(session, &self.actor, seen)?;
        let stated = facts::changes(session, &self.actor, &comments, &after)?;
        facts::record(session, &self.actor, reason, &stated)?;
        let commented: BTreeSet<Subject> = after
            .iter()
            .filter(|(subject, comment)| {
                subject.column.is_none() && comments.get(*subject) != Some(*comment)
            })
            .map(|(subject, _)| subject.clone())
            .chain(
                comments
                    .keys()
                    .filter(|s| s.column.is_none() && !after.contains_key(*s))
                    .cloned(),
            )
            .collect();
        let mut changed = Changed {
            objects: effects.written.union(&effects.reshaped).cloned().collect(),
            facts: stated
                .iter()
                .map(|s| (s.subject.to_string(), s.key.clone()))
                .collect(),
            views: BTreeSet::new(),
            asked,
        };
        if !stated.is_empty() {
            changed.objects.insert(Subject::object(LEDGER, "statement"));
        }
        clock.lap("facts");
        changed.views = derive_lineage(session, effects, &before, &objects, &kept, &commented)?;
        let graph = Graph::load(session)?;
        clock.lap("lineage");

        // validate, on the state the call leaves
        facts::declared_once(session)?;
        facts::relationships(session)?;
        results::validate(session, &kept, &graph, &objects)?;
        clock.lap("validate");

        // bring up to date
        let (brought, rejected) = results::bring_up_to_date(
            session,
            &kept,
            &graph,
            &before,
            &objects,
            &kept_here,
            &mut changed,
        )?;
        clock.lap("bring up to date");
        // a kept table brought to its view's columns lost those the view
        // no longer returns, and with them their comments: those facts
        // are withdrawn, and a person's are not an agent's to withdraw
        let settled = catalog::comments(session)?;
        let lost =
            facts::changes(session, &self.actor, &after, &settled).map_err(|e| match e.code() {
                Some("stated_by_a_person") => refused(
                    "agreed_column",
                    format!(
                        "a view no longer returns a column of its table as it was agreed, in name \
                         or in type, and the column's facts are a person's: {e} A view that fills \
                         an agreed table returns its columns with their types."
                    ),
                ),
                _ => e,
            })?;
        facts::record(session, &self.actor, reason, &lost)?;
        clock.lap("withdrawn facts");
        Ok(Ran {
            outcomes,
            stated: stated.len() + lost.len(),
            carried_over,
            brought,
            touched: changed
                .objects
                .iter()
                .filter(|o| o.schema != LEDGER)
                .cloned()
                .collect(),
            kept,
            graph,
            changed,
            rejected,
        })
    }
}

/// What a snapshot changed in one table, from the change feed.
fn table_change(session: &Session, table: &Subject, snapshot: i64) -> Option<TableChange> {
    let feed = format!(
        "ducklake_table_changes('{LAKE}', {}, {}, {snapshot}, {snapshot})",
        quote_text(&table.schema),
        quote_text(table.object.as_deref()?)
    );
    let counts: BTreeMap<String, u64> = session
        .texts(
            &format!("SELECT change_type, count(*) FROM {feed} GROUP BY 1"),
            &[],
        )
        .ok()?
        .into_iter()
        .filter_map(|row| match row.as_slice() {
            [Some(kind), Some(n)] => Some((kind.clone(), n.parse().ok()?)),
            _ => None,
        })
        .collect();
    let of = |kind: &str| counts.get(kind).copied().unwrap_or(0);
    let mut change = TableChange {
        table: table.to_string(),
        inserted: of("insert"),
        deleted: of("delete"),
        updated: of("update_postimage"),
        values: Vec::new(),
    };
    if change.inserted + change.deleted + change.updated == 0 {
        return None;
    }
    if change.updated > 0 {
        let columns = catalog::columns(session, table).ok()?;
        let select: Vec<String> = columns
            .iter()
            .map(|c| {
                format!(
                    "count(*) FILTER (a.{0} IS DISTINCT FROM b.{0})",
                    quote_name(&c.name)
                )
            })
            .collect();
        let row = session
            .texts(
                &format!(
                    "WITH c AS (SELECT * FROM {feed}) SELECT {} \
                     FROM (SELECT * FROM c WHERE change_type = 'update_preimage') a \
                     JOIN (SELECT * FROM c WHERE change_type = 'update_postimage') b USING (rowid)",
                    select.join(", ")
                ),
                &[],
            )
            .ok()?
            .into_iter()
            .next()
            .unwrap_or_default();
        change.values = columns
            .into_iter()
            .zip(row)
            .filter_map(|(column, n)| Some((column.name, n?.parse().ok()?)))
            .filter(|(_, n)| *n > 0)
            .collect();
    }
    Some(change)
}

/// The measures the snapshot moved.
fn moved(session: &Session, snapshot: i64) -> Vec<Moved> {
    session
        .texts(
            &format!(
                "SELECT subject, measure, part, before::VARCHAR, value::VARCHAR \
                 FROM {LAKE}.{LEDGER}.drift WHERE snapshot_id = {snapshot} \
                 ORDER BY subject, measure, part"
            ),
            &[],
        )
        .unwrap_or_default()
        .into_iter()
        .filter_map(|row| match row.as_slice() {
            [Some(subject), Some(measure), Some(part), before, now] => Some(Moved {
                subject: subject.clone(),
                measure: measure.clone(),
                part: part.clone(),
                before: before.as_deref().and_then(|v| v.parse().ok()),
                now: now.as_deref().and_then(|v| v.parse().ok()),
            }),
            _ => None,
        })
        .collect()
}

impl Write for Call {
    type Output = Called;
    type Error = Refusal;

    fn run(&mut self, session: &Session) -> Result<Option<Commit>, Refusal> {
        self.ran = None;
        let Some(reason) = self.reason.clone() else {
            return Err(refused(
                "no_reason",
                "this call changes the lake and carries no reason. Send it again with `reason`: \
                 one sentence on why, as a person reading the history would need it. Nothing was \
                 stored."
                    .to_string(),
            ));
        };
        self.ran = Some(self.stages(session, &reason)?);
        Ok(Some(Commit {
            author: self.actor.author(),
            message: reason,
            results_of: None,
        }))
    }

    /// The stages "measure" and "answer", after the commit: the checks
    /// and measures the write made due, stored in a transaction of
    /// their own, and what the snapshot changed and moved.
    fn finish(self, session: &Session, snapshot: Option<i64>) -> Called {
        let Some(ran) = self.ran else {
            return Called::default();
        };
        let mut clock = Clock::default();
        // the write is stored; where its results cannot be, the answer
        // says so
        let (checks, unmeasured) = match snapshot {
            Some(snapshot) => match results::after_write(
                session,
                snapshot,
                &ran.kept,
                &ran.graph,
                &ran.changed,
                &ran.rejected,
            ) {
                Ok(checks) => (checks, None),
                Err(e) => (Vec::new(), Some(e.to_string())),
            },
            None => (Vec::new(), None),
        };
        clock.lap("measure");
        let (changed, moved) = match snapshot {
            Some(snapshot) => (
                ran.touched
                    .iter()
                    .filter_map(|table| table_change(session, table, snapshot))
                    .collect(),
                moved(session, snapshot),
            ),
            None => (Vec::new(), Vec::new()),
        };
        let standing = session
            .texts(
                &format!(
                    "SELECT count(*) FILTER (broken_rows > 0 OR error IS NOT NULL)::VARCHAR, \
                            count(*) FILTER (broken_rows = 0 AND tested = 'untested')::VARCHAR \
                     FROM {LAKE}.{LEDGER}.check_state"
                ),
                &[],
            )
            .unwrap_or_default();
        clock.lap("answer");
        let standing = |i: usize| {
            standing
                .first()
                .and_then(|row| row.get(i)?.as_deref()?.parse().ok())
                .unwrap_or(0)
        };
        Called {
            outcomes: ran.outcomes,
            wrote: true,
            snapshot,
            checks_not_green: standing(0),
            checks_green_untested: standing(1),
            stated: ran.stated,
            carried_over: ran.carried_over,
            brought: ran.brought,
            checks,
            unmeasured,
            moved,
            changed,
        }
    }
}

/// A call that only reads, on a reading connection: none where one of
/// its statements is of a kind that writes, and the call goes to the
/// writer.
pub(crate) fn read(
    session: &Session,
    actor: &Actor,
    schema: Option<&str>,
    statements: &str,
    cap: usize,
) -> Result<Option<Called>, Refusal> {
    enter(session, schema)?;
    let pieces = pieces(session, statements)?;
    if pieces
        .iter()
        .any(|p| !matches!(p.parsed, Parsed::Select | Parsed::Set))
    {
        return Ok(None);
    }
    session.run("BEGIN TRANSACTION READ ONLY")?;
    let ran: Result<Vec<Outcome>, Refusal> = pieces
        .iter()
        .enumerate()
        .map(|(i, piece)| {
            analyse(session, piece)
                .and_then(|analysed| {
                    admit(actor, &analysed, &BTreeSet::new())?;
                    execute(session, &analysed, cap)
                })
                .map_err(|e| at(i, pieces.len(), e))
        })
        .collect();
    let _ = session.run("ROLLBACK");
    Ok(Some(Called {
        outcomes: ran?,
        ..Called::default()
    }))
}
