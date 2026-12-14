//! `gloss_lineage(query, tables)`: what a query reads, column by column, worked out when asked. Nothing of it is
//! stored: a view's text and the columns of what it names are the lake's, and this reads them as they are.
//!
//! `query`: a query, as DuckLake keeps a view's. `tables`: JSON, the tables and views it may name with their
//! columns, `[{schema_name, part, object_name, columns: [{name, type}]}]`. The answer is JSON:
//! `{columns: [{name, position, made_by, from: [{schema_name, part, object_name, column_name}]}],
//!   rows: [{schema_name, part, object_name, column_name, used_in}]}`: per output column the columns its value comes
//! from, and the columns that decide which rows there are (joins, filters, groups). A source that is no table or
//! view of the lake has `written` in place of its place; constants written into the query are
//! a source `{constants}`; where polyglot follows a column to a name inside the query and not to a table (a
//! subquery in FROM that names a table beside it), the source has `inside` with that name: not read further. A table's row
//! (`hash(t)`) is each of its columns. A query that cannot be read answers `{error}`; a NULL
//! answers NULL. The same reading as at the door, on the same threads; the rows of a call side by side.

use glossdb_engine::{FunctionRow, TextFunction};

use crate::door;

pub const FUNCTION: TextFunction = TextFunction {
    name: "gloss_lineage",
    parameters: &["query", "tables"],
    answer,
};

fn answer(rows: Vec<FunctionRow>) -> Vec<Option<String>> {
    door::each(&rows, |row| {
        let (query, tables) = (row.first()?.as_ref()?, row.get(1)?.as_ref()?);
        let tables = serde_json::from_str(tables).unwrap_or(serde_json::Value::Null);
        Some(door::lineage(query, &tables).to_string())
    })
}
