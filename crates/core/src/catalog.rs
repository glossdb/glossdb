//! What the lake's catalog holds, as the open transaction sees it.

use std::collections::{BTreeMap, BTreeSet};

use glossdb_engine::{EngineError, LAKE, Session};

use crate::ledger::LEDGER;
use crate::subject::Subject;

/// A table or a view of the lake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object {
    pub view: bool,
    /// The engine's id for it: a table or a view that a call replaces is
    /// a new object with a new id.
    pub id: String,
}

/// Every comment in the lake outside the ledger's schema, by subject. A
/// schema's comment is the newest row a caller wrote for it in the
/// ledger: the engine holds none for a schema.
pub fn comments(session: &Session) -> Result<BTreeMap<Subject, String>, EngineError> {
    let sql = format!(
        "SELECT schema_name, table_name, column_name, comment FROM {LAKE}.{LEDGER}.catalog_columns \
           WHERE database_name = '{LAKE}' AND schema_name <> '{LEDGER}' AND comment IS NOT NULL \
         UNION ALL SELECT schema_name, table_name, NULL, comment FROM {LAKE}.{LEDGER}.catalog_tables \
           WHERE database_name = '{LAKE}' AND schema_name <> '{LEDGER}' AND comment IS NOT NULL \
         UNION ALL SELECT schema_name, view_name, NULL, comment FROM {LAKE}.{LEDGER}.catalog_views \
           WHERE database_name = '{LAKE}' AND NOT internal \
             AND comment IS NOT NULL \
         UNION ALL SELECT schema_name, NULL, NULL, comment FROM ( \
           SELECT schema_name, comment FROM {LAKE}.{LEDGER}.schema_comment \
           QUALIFY row_number() OVER (PARTITION BY schema_name \
                                      ORDER BY snapshot_id DESC NULLS FIRST, rowid DESC) = 1) \
           WHERE comment IS NOT NULL AND schema_name <> '{LEDGER}' AND schema_name IN ( \
             SELECT schema_name FROM {LAKE}.{LEDGER}.catalog_schemas WHERE database_name = '{LAKE}')"
    );
    Ok(session
        .texts(&sql, &[])?
        .into_iter()
        .filter_map(|row| match row.as_slice() {
            [Some(schema), object, column, Some(comment)] => Some((
                Subject {
                    schema: schema.clone(),
                    object: object.clone(),
                    column: column.clone(),
                },
                comment.clone(),
            )),
            _ => None,
        })
        .collect())
}

/// Every table and view of the lake, the ledger's included.
pub fn objects(session: &Session) -> Result<BTreeMap<Subject, Object>, EngineError> {
    let sql = format!(
        "SELECT false, schema_name, table_name, table_oid::VARCHAR FROM {LAKE}.{LEDGER}.catalog_tables \
           WHERE database_name = '{LAKE}' \
         UNION ALL SELECT true, schema_name, view_name, view_oid::VARCHAR FROM {LAKE}.{LEDGER}.catalog_views \
           WHERE database_name = '{LAKE}' AND NOT internal"
    );
    Ok(session
        .texts(&sql, &[])?
        .into_iter()
        .filter_map(|row| match row.as_slice() {
            [Some(view), Some(schema), Some(name), Some(id)] => Some((
                Subject::object(schema, name),
                Object {
                    view: view == "true",
                    id: id.clone(),
                },
            )),
            _ => None,
        })
        .collect())
}

/// The macros of the lake outside the ledger's schema, each by schema
/// and name.
pub fn macros(session: &Session) -> Result<BTreeSet<(String, String)>, EngineError> {
    let sql = format!(
        "SELECT DISTINCT schema_name, function_name FROM duckdb_functions() \
           WHERE database_name = '{LAKE}' AND schema_name <> '{LEDGER}' \
             AND function_type IN ('macro', 'table_macro')"
    );
    Ok(session
        .texts(&sql, &[])?
        .into_iter()
        .filter_map(|row| match row.as_slice() {
            [Some(schema), Some(name)] => Some((schema.clone(), name.clone())),
            _ => None,
        })
        .collect())
}

/// A column of a table or a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    /// Its type as the engine writes it, parameters included.
    pub kind: String,
    /// Whether its values add up: a number, as the engine classes its
    /// type. A list of numbers is no number.
    pub adds_up: bool,
}

/// The columns of a table or a view of `database`, in order, each with
/// its type.
pub fn columns_in(
    session: &Session,
    database: &str,
    schema: &str,
    object: &str,
) -> Result<Vec<Column>, EngineError> {
    // the lake names a schema whole; another database has no parts
    let catalog = if database == LAKE {
        format!("{LAKE}.{LEDGER}.catalog_columns")
    } else {
        format!(
            "(SELECT k.*, y.type_category FROM duckdb_columns() k \
              LEFT JOIN ({}) y ON y.type_oid = k.data_type_id)",
            crate::ledger::TYPES
        )
    };
    session
        .texts(
            &format!(
                "SELECT column_name, data_type, coalesce(type_category = 'NUMERIC', false)::VARCHAR \
                 FROM {catalog} WHERE database_name = $database \
                 AND schema_name = $schema AND table_name = $object ORDER BY column_index"
            ),
            &[
                ("database", database),
                ("schema", schema),
                ("object", object),
            ],
        )?
        .into_iter()
        .map(|row| match row.as_slice() {
            [Some(name), Some(kind), Some(adds_up)] => Ok(Column {
                name: name.clone(),
                kind: kind.clone(),
                adds_up: adds_up == "true",
            }),
            _ => Err(EngineError::Refused(format!(
                "the catalog names a column of {schema}.{object} without its name or type"
            ))),
        })
        .collect()
}

/// The columns of a table or a view of the lake.
pub fn columns(session: &Session, object: &Subject) -> Result<Vec<Column>, EngineError> {
    columns_in(
        session,
        LAKE,
        &object.schema,
        object.object.as_deref().unwrap_or(""),
    )
}

/// The schema a name without one is looked up in.
pub fn current_schema(session: &Session) -> Result<String, EngineError> {
    Ok(session
        .text("SELECT current_schema()", &[])?
        .unwrap_or_else(|| "main".to_string()))
}
