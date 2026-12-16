//! `gloss_lineage(query, named)`: what a query reads, column by column, worked out when asked. Nothing of it is
//! stored: a view's text and the columns of what it names are the lake's, and this reads them as they are.
//!
//! `query`: a query, as DuckLake keeps a view's. `named`: JSON, the tables and views it and the macros it calls may
//! name with their columns, `[{schema_name, part, object_name, columns: [{name, type}]}]`, and those macros,
//! `[{schema_name, part, object_name, kind, forms: [{parameters, query}]}]`. The answer is JSON:
//! `{columns: [<name>], edges: [{column_name, basis, made_by, needs: {schema_name, part, object_name}, in_column}]}`:
//! per output column the columns its value comes from (`basis` 'value'), and with an empty `column_name` the columns
//! that decide which rows there are ('rows': joins, filters, groups). `needs` null: constants written into the query.
//! `basis` 'not read': polyglot follows the column to a name inside the query and not to a table, `made_by` says where.
//! A table's row (`hash(t)`) is each of its columns. A query that cannot be read answers `{error}`; a NULL
//! answers NULL. The same reading as at the door, on the same threads; the rows of a call side by side.

use glossdb_engine::{FunctionRow, TextFunction};

use crate::door;

pub const FUNCTION: TextFunction = TextFunction {
    name: "gloss_lineage",
    parameters: &["query", "named"],
    answer,
};

fn answer(rows: Vec<FunctionRow>) -> Vec<Option<String>> {
    door::each(&rows, |row| {
        let (query, named) = (row.first()?.as_ref()?, row.get(1)?.as_ref()?);
        let named = serde_json::from_str(named).unwrap_or(serde_json::Value::Null);
        Some(door::lineage(query, &named).to_string())
    })
}
