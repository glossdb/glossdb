-- What DuckLake does not record, kept in memory beside the lake and seen by every connection: who depends on whom, the
-- columns of views, and which column is made from which. Nothing DuckLake records is copied here. It is of now only, and
-- made again at every start. A thing is known by its place and kind (gloss._lib.thing), not by its id in DuckLake,
-- which is new with every replacement.
ATTACH ':memory:' AS gloss_model;
-- the snapshot the model was last brought up to, with the lake's version of its definitions then
CREATE TABLE gloss_model.at (snapshot_id BIGINT, schema_version BIGINT);
-- the names of the engine's own functions: what is called by another name is a macro of the lake
CREATE TABLE gloss_model.function AS SELECT DISTINCT lower(function_name) AS name FROM duckdb_functions() WHERE database_name = 'system';
-- Who depends on whom. `thing` reads `needs`: its text names it (`evidence` 'text'), or the engine's plan of its text
-- scans it and no path of texts leads there, as with a table looked up by a string (`evidence` 'plan').
CREATE TABLE gloss_model.reads (thing STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, kind VARCHAR),
                                needs STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, kind VARCHAR), evidence VARCHAR);
-- The table each build view fills: the view by its name in the catalog and as a thing (`producer`), the table as a
-- thing (`destination`) and by its name (`target`), as the catalog spells it once it is there. The plan of a load,
-- the key a table has from its build view and the result of a load in the contract read this one mapping.
CREATE TABLE gloss_model.target (schema_name VARCHAR, part VARCHAR, object_name VARCHAR,
                                 producer STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, kind VARCHAR),
                                 destination STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, kind VARCHAR),
                                 target VARCHAR[]);
-- The graph: `<view or macro> reads <thing>`, `<table> filled by <view>`.
CREATE VIEW gloss_model.edge AS
SELECT thing, 'reads' AS relationship, needs FROM gloss_model.reads
UNION ALL SELECT destination, 'filled by', producer FROM gloss_model.target;
-- per view, its columns as the engine binds it. A view the engine does not accept has none.
CREATE TABLE gloss_model.column (thing STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, kind VARCHAR),
                                 column_order BIGINT, column_name VARCHAR, column_type VARCHAR);
-- per view, each of its columns with the columns its value is made from (`basis` 'value') and, with no column name, the
-- columns that decide which rows it has, with `*` for each table or view whose rows it reads (`basis` 'rows'), from the
-- engine's plan of its text (crates/core/src/plan.rs). One step: the columns are of the tables and views named there. What is made from
-- no column of the lake (constants, a file) names the view itself and no column.
CREATE TABLE gloss_model.column_edge (thing STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, kind VARCHAR), column_name VARCHAR, basis VARCHAR,
                                      needs STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, kind VARCHAR), in_column VARCHAR);
-- per view the engine no longer accepts: the columns its text names that a table no longer has
CREATE TABLE gloss_model.gone (thing STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, kind VARCHAR),
                               needs STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, kind VARCHAR), column_name VARCHAR);
-- The stand-ins: every table and view of the lake again as an empty table with its columns, and every macro. A view's text is
-- planned here, so that a view it names is a table with columns and the plan ends there. (`json_serialize_plan` on the
-- lake itself would go through every view below, to its tables.) Hidden: the engine's lists of tables, columns and
-- schemas do not have it, or a caller would find every table twice.
ATTACH ':memory:' AS gloss_shape (HIDDEN);
