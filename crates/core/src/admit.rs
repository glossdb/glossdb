//! The first two stages of a call: what a statement is, from the
//! engine's parser and the plan it binds, and whether it is run. No rule
//! here reads a statement's text.

use std::collections::BTreeSet;

use glossdb_engine::{LAKE, Parsed, Piece, Session};
use glossdb_plan::parsed::relations;
use glossdb_plan::{Entry, Kind, Name, PARTS, Relation, Statement, Unread, statements};

use crate::actor::{Actor, ActorKind};
use crate::catalog;
use crate::ledger::{LEDGER, PERSONS, SERVERS};
use crate::refusal::{Refusal, refused};
use crate::subject::{Subject, tree_and_part};

/// One statement of a call, as the engine sees it.
#[derive(Debug, Clone)]
pub struct Analysed {
    pub text: String,
    pub statement: Statement,
}

/// The table functions a query may call: they read the catalog, the
/// lake's own history, or nothing at all.
pub const READS: &[&str] = &[
    // the lake's own table macros, made with the ledger
    "key_repeats",
    "orphans",
    "text_shape",
    "value_overlap",
    "ducklake_current_snapshot",
    "ducklake_last_committed_snapshot",
    "ducklake_list_files",
    "ducklake_options",
    "ducklake_scan",
    "ducklake_settings",
    "ducklake_snapshots",
    "ducklake_table_changes",
    "ducklake_table_deletions",
    "ducklake_table_info",
    "ducklake_table_insertions",
    "generate_series",
    "histogram",
    "histogram_values",
    "icu_calendar_names",
    "json_each",
    "json_tree",
    "pg_timezone_names",
    "query",
    "query_table",
    "range",
    "repeat",
    "repeat_row",
    "seq_scan",
    "summary",
    "test_all_types",
    "test_vector_types",
    "unnest",
    "which_secret",
];

/// The prefixes of table functions that read the engine's catalog and
/// state.
pub const READ_PREFIXES: &[&str] = &["duckdb_", "pragma_"];

/// The table functions that read a file. A file is read by a load.
pub const FILES: &[&str] = &[
    "arrow_scan",
    "arrow_scan_dumb",
    "glob",
    "pandas_scan",
    "parquet_bloom_probe",
    "parquet_file_metadata",
    "parquet_full_metadata",
    "parquet_kv_metadata",
    "parquet_metadata",
    "parquet_page_index",
    "parquet_scan",
    "parquet_schema",
    "python_arrow_scan",
    "python_map_function",
    "read_blob",
    "read_csv",
    "read_csv_auto",
    "read_duckdb",
    "read_json",
    "read_json_auto",
    "read_json_objects",
    "read_json_objects_auto",
    "read_ndjson",
    "read_ndjson_auto",
    "read_ndjson_objects",
    "read_parquet",
    "read_single_csv_file",
    "read_single_json_file",
    "read_single_parquet_file",
    "read_text",
    "sniff_csv",
];

/// The table functions that change the engine or the lake behind the
/// call's transaction. They are the server's.
pub const CLOSED: &[&str] = &[
    "add_grammar_extension",
    "checkpoint",
    "create_external_resource",
    "deregister_external_resource",
    "destroy_external_resource",
    "disable_logging",
    "disable_profiling",
    "ducklake_add_data_files",
    "ducklake_cleanup_old_files",
    "ducklake_commit",
    "ducklake_delete_orphaned_files",
    "ducklake_expire_snapshots",
    "ducklake_flush_inlined_data",
    "ducklake_merge_adjacent_files",
    "ducklake_rewrite_data_files",
    "ducklake_set_commit_message",
    "ducklake_set_option",
    "enable_logging",
    "enable_profiling",
    "force_checkpoint",
    "json_execute_serialized_sql",
    "register_external_resource",
    "register_external_resource_type",
    "remove_grammar_extension",
    "truncate_duckdb_logs",
];

/// Whether a query may call the table function.
pub fn reads(function: &str) -> bool {
    READS.contains(&function) || READ_PREFIXES.iter().any(|p| function.starts_with(p))
}

const LOAD_HINT: &str = "A file is read by a load: a view over the file whose comment carries \
    `load` and `table`. The server keeps its rows in that table, and queries read the table.";

/// What no caller runs here, by the parser's name for it, and why.
fn closed(parsed: Parsed) -> Option<(&'static str, &'static str)> {
    Some(match parsed {
        Parsed::Transaction => (
            "BEGIN, COMMIT and ROLLBACK",
            "a call is one transaction: it commits when every statement ran and every rule held",
        ),
        Parsed::Pragma => ("PRAGMA", "the engine's settings are the server's"),
        Parsed::Attach | Parsed::Detach => (
            "ATTACH and DETACH",
            "what the engine attaches is the server's",
        ),
        Parsed::Load => (
            "INSTALL and LOAD",
            "the engine's extensions are the server's",
        ),
        Parsed::Call => (
            "CALL",
            "the lake's options, its maintenance and its commit message are the server's",
        ),
        Parsed::Export => ("EXPORT", "the lake stays where it is"),
        Parsed::Copy => (
            "COPY",
            "data does not leave through a statement, and a file is read by a load",
        ),
        Parsed::Explain => ("EXPLAIN", "it may run the statement it explains"),
        Parsed::Prepare | Parsed::Execute => (
            "PREPARE and EXECUTE",
            "a statement is planned as it is sent",
        ),
        Parsed::Other(_) => (
            "this kind of statement",
            "the server does not know what it does",
        ),
        Parsed::Select
        | Parsed::Insert
        | Parsed::Update
        | Parsed::Delete
        | Parsed::Merge
        | Parsed::Create
        | Parsed::Alter
        | Parsed::Drop
        | Parsed::Set => return None,
    })
}

/// The names a statement writes to, made the catalog's spelling: the
/// one place a name in another case becomes the name the server keeps.
fn respell(session: &Session, kind: &mut Kind) -> Result<(), Refusal> {
    match kind {
        Kind::Insert(name)
        | Kind::Update(name)
        | Kind::Delete(name)
        | Kind::Merge(name)
        | Kind::CreateTable(name)
        | Kind::CreateView(name)
        | Kind::CreateSchema(name)
        | Kind::CreateMacro(name)
        | Kind::Alter(name)
        | Kind::Drop { name, .. } => *name = catalog::spelled(session, name)?,
        Kind::Comment { name, column, .. } => {
            *name = catalog::spelled(session, name)?;
            if let Some(written) = column {
                *written = catalog::spelled_column(session, name, written)?;
            }
        }
        Kind::Query | Kind::Set(_) | Kind::Other(_) => {}
    }
    Ok(())
}

/// The stage "analyse": the statement's plan, read. A statement of a
/// closed kind is refused before it is planned.
pub fn analyse(session: &Session, piece: &Piece) -> Result<Analysed, Refusal> {
    if let Some((what, why)) = closed(piece.parsed) {
        return Err(refused("closed", format!("{what} is not run here: {why}")));
    }
    let mut planned = match statements(&session.plan(&piece.text)?) {
        Ok(planned) => planned,
        Err(Unread::Engine(message)) => return Err(Refusal::Engine(message)),
        Err(Unread::Unwritten(message)) => {
            // the one thing asked of the parsed tree: does the query
            // read a file
            let file = piece.parsed == Parsed::Select
                && relations(&session.parsed(&piece.text)?).is_ok_and(|named| {
                    named.iter().any(|r| match r {
                        Relation::Function { name, .. } => FILES.contains(&name.as_str()),
                        Relation::Named { .. } => false,
                    })
                });
            return Err(if file {
                refused(
                    "file_outside_load",
                    format!("this query reads a file. {LOAD_HINT}"),
                )
            } else {
                refused(
                    "not_planned",
                    format!(
                        "the engine could not write out its plan for this statement ({message}), \
                         so the server cannot see what it reads and writes, and does not run it. \
                         Where it reads a file: {LOAD_HINT}"
                    ),
                )
            });
        }
        Err(other) => return Err(refused("not_read", other.to_string())),
    };
    match (planned.pop(), planned.is_empty()) {
        (Some(mut statement), true) => {
            respell(session, &mut statement.kind)?;
            Ok(Analysed {
                text: piece.text.clone(),
                statement,
            })
        }
        _ => Err(refused(
            "not_read",
            "the engine planned this statement as none or as several".to_string(),
        )),
    }
}

/// What a statement writes: the object, and whether it changes the
/// object itself and not its rows.
fn target(kind: &Kind) -> Option<(&Name, bool)> {
    Some(match kind {
        Kind::Insert(name) | Kind::Update(name) | Kind::Delete(name) | Kind::Merge(name) => {
            (name, false)
        }
        Kind::CreateTable(name)
        | Kind::CreateView(name)
        | Kind::CreateSchema(name)
        | Kind::CreateMacro(name)
        | Kind::Alter(name)
        | Kind::Drop { name, .. }
        | Kind::Comment { name, .. } => (name, true),
        Kind::Query | Kind::Set(_) | Kind::Other(_) => return None,
    })
}

/// Whether a name is the ledger's schema or in it.
fn in_ledger(kind: &Kind, name: &Name) -> bool {
    let schema = matches!(
        kind,
        Kind::CreateSchema(_)
            | Kind::Drop {
                entry: Entry::Schema,
                ..
            }
    );
    tree_and_part(&name.schema).0 == LEDGER || (schema && name.object == LEDGER)
}

/// The stage "admit": the rules over one analysed statement. `results`
/// are the tables the server keeps for kept queries.
pub fn admit(
    actor: &Actor,
    analysed: &Analysed,
    results: &BTreeSet<Subject>,
) -> Result<(), Refusal> {
    let statement = &analysed.statement;
    match &statement.kind {
        Kind::Set(name) if name == "schema" => {}
        Kind::Set(_) => {
            return Err(refused(
                "closed",
                "SET and RESET are not run here: the engine's settings are the server's"
                    .to_string(),
            ));
        }
        Kind::Other(operator) => {
            return Err(refused(
                "closed",
                format!(
                    "this statement is not run here: the server does not know what {operator} \
                     does to the lake"
                ),
            ));
        }
        _ => {}
    }
    // the layout of a tree: its tables, and the two parts beside them
    match &statement.kind {
        Kind::CreateTable(name) | Kind::CreateView(name)
            if name.object.is_empty() || PARTS.contains(&name.object.as_str()) =>
        {
            return Err(refused(
                "reserved_name",
                format!(
                    "`{}` and `{}` are the parts of a schema, where its steps and its checks \
                     live: no table or view bears one of these names. Give it another name, or \
                     create it inside the part: `<schema>.{}.<name>`.",
                    PARTS[0], PARTS[1], PARTS[0]
                ),
            ));
        }
        Kind::CreateSchema(name)
            if !name.object.is_empty()
                || PARTS.contains(&name.schema.as_str())
                || tree_and_part(&name.schema).0.contains('.') =>
        {
            return Err(refused(
                "schema_layout",
                format!(
                    "a schema of the lake is a top-level schema, or one of the two parts of one: \
                     `<schema>.{}` for its steps, `<schema>.{}` for its checks. Nothing lies \
                     deeper, no schema bears a part's name by itself, and a schema's name holds \
                     no dot.",
                    PARTS[0], PARTS[1]
                ),
            ));
        }
        _ => {}
    }
    if let Some(operator) = statement.reads.unknown.first() {
        return Err(refused(
            "not_read",
            format!(
                "this statement is not run: its plan holds {operator}, and the server does not \
                 know what that reads or writes"
            ),
        ));
    }
    for function in &statement.reads.functions {
        if reads(function) {
            continue;
        }
        return Err(if FILES.contains(&function.as_str()) {
            refused(
                "file_outside_load",
                format!("`{function}` reads a file. {LOAD_HINT}"),
            )
        } else {
            refused(
                "closed",
                format!(
                    "`{function}` is not called here: what changes the engine or the lake \
                     behind a call is the server's"
                ),
            )
        });
    }
    let Some((name, object)) = target(&statement.kind) else {
        return Ok(());
    };
    if name.catalog != LAKE {
        return Err(refused(
            "outside_lake",
            format!(
                "this statement writes `{}`, which is not in the lake. A call writes the lake \
                 and nothing else; a temporary table does not outlast it.",
                name.catalog
            ),
        ));
    }
    // the server makes its own reads in a call like any other
    if in_ledger(&statement.kind, name) && actor.kind != ActorKind::Server {
        if object {
            return Err(refused(
                "kept_table",
                format!(
                    "the schema `{LEDGER}` is the server's: its tables, views and macros are \
                         not created, changed or dropped by a call"
                ),
            ));
        }
        let table = name.object.as_str();
        if SERVERS.contains(&table) {
            return Err(refused(
                "kept_table",
                format!(
                    "{LEDGER}.{table} is written by the server: from the comments a call \
                     leaves, and from the checks, measures and kept queries it runs"
                ),
            ));
        }
        if actor.kind == ActorKind::Agent && PERSONS.contains(&table) {
            return Err(refused(
                "kept_table",
                format!("{LEDGER}.{table} is not an agent's to write: it holds a person's word"),
            ));
        }
        return Ok(());
    }
    let written = Subject::object(&name.schema, &name.object);
    if results.contains(&written) && !matches!(statement.kind, Kind::Comment { .. }) {
        return Err(refused(
            "result_table",
            format!(
                "{written} holds the rows of a kept query: the server writes it. Change the \
                 view whose comment names it under `table`, and the table follows."
            ),
        ));
    }
    Ok(())
}
