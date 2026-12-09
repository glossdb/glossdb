//! The server's own functions inside the engine: what a read needs and SQL cannot do by itself. Each in its file.

use glossdb_engine::TextFunction;

mod lineage;

pub const ALL: [TextFunction; 1] = [lineage::FUNCTION];
