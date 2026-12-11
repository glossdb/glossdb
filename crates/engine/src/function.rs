//! A function of the server's own inside the engine: text in, text out. It is registered once, through one
//! connection, and is there for every connection of the instance (run on DuckDB 2.0.1). Not a loadable extension:
//! it is compiled into the server and lives as long as the instance.
//!
//! The engine's memory stays on the engine's thread. The rows of a call are copied out of the engine's vectors
//! here, the function gets only those copies and hands back owned texts, and this thread writes them into the
//! engine's output. What a function does with its rows, on which threads, is its own.

use duckdb_neo::DuckDBType;
use duckdb_neo::connection::{Connection, Context};
use duckdb_neo::data_chunk::VectorCollection;
use duckdb_neo::scalar::MicroScalar;
use duckdb_neo::signature::{FunctionParameter, SignatureBuilder};
use duckdb_neo::vector::{StorageKind, Vector};

use crate::Error;

/// One row of a call: a text or NULL for each parameter.
pub type Row = Vec<Option<String>>;

pub struct TextFunction {
    /// The name it is called by in SQL.
    pub name: &'static str,
    /// Its parameters, each a text.
    pub parameters: &'static [&'static str],
    /// The answer for each row the engine hands over in one call, in their order: a text or NULL.
    pub answer: fn(Vec<Row>) -> Vec<Option<String>>,
}

pub(crate) fn register(conn: &Connection, function: &TextFunction) -> Result<(), Error> {
    let mut signature = SignatureBuilder::new();
    for name in function.parameters {
        signature = signature.param(FunctionParameter::new::<String>(*name));
    }
    let (count, answer) = (function.parameters.len(), function.answer);
    MicroScalar::with_signature(
        function.name,
        signature.return_type(String::logical_type(conn)?),
        move |_: &Context, input: &mut VectorCollection, mut output: Vector<'_, String>| {
            let rows = input.row_count()?;
            // each parameter's values as owned texts; a constant vector holds one value for every row
            let mut columns = Vec::with_capacity(count);
            for at in 0..count {
                let mut vector = input.get_vector_at_mut::<String>(at)?;
                if vector.storage_kind() == StorageKind::Other {
                    vector.flatten()?;
                }
                let values: Vec<Option<String>> = vector
                    .row_reader()?
                    .iter()
                    .map(|value| value.map(|text| text.to_string()))
                    .collect();
                columns.push(values);
            }
            let asked: Vec<Row> = (0..rows)
                .map(|row| {
                    columns
                        .iter()
                        .map(|values| {
                            values
                                .get(row.min(values.len().saturating_sub(1)))
                                .cloned()
                                .flatten()
                        })
                        .collect()
                })
                .collect();
            let answers = answer(asked);
            output.set_size(rows as _)?;
            for row in 0..rows {
                match answers.get(row).and_then(Option::as_ref) {
                    Some(text) => output.row_writer()?.set(row, text)?,
                    None => output.row_writer()?.set_null(row)?,
                }
            }
            Ok(())
        },
    )
    .register(conn)?;
    Ok(())
}
