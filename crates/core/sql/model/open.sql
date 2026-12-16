-- What DuckLake does not record, kept in memory beside the lake and seen by every connection: who depends on whom, the
-- columns of views, and which column is made from which. Nothing DuckLake records is copied here. It is of now only, and
-- made again at every start. A thing is known by its place and kind (gloss._lib.thing), not by its id in DuckLake,
-- which is new with every replacement.
ATTACH ':memory:' AS gloss_model;
-- the snapshot the model was last brought up to, with the lake's version of its definitions then
CREATE TABLE gloss_model.at (snapshot_id BIGINT, schema_version BIGINT);
-- the names of the engine's own functions: what is called by another name is a macro of the lake
CREATE TABLE gloss_model.function AS SELECT DISTINCT lower(function_name) AS name FROM duckdb_functions() WHERE database_name = 'system';
-- who depends on whom: `thing` reads `needs`, or `thing` is filled by `needs` (lake.sql, the graph)
CREATE TABLE gloss_model.edge (thing STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, kind VARCHAR), relationship VARCHAR,
                               needs STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, kind VARCHAR));
-- per view, its columns as the engine binds it. A view the engine does not accept has none.
CREATE TABLE gloss_model.column (thing STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, kind VARCHAR),
                                 column_order BIGINT, column_name VARCHAR, column_type VARCHAR);
-- per view, each of its columns with the columns its value is made from (`basis` 'value', `made_by`: direct, expression,
-- aggregation, …) and, with no column name, the columns that decide which rows it has (`basis` 'rows', `made_by`: join,
-- filter, group, …), as polyglot-sql reads its text with that of the macros it calls (gloss._lib.step). One step: the
-- columns are of the tables and views named there. What is made from constants written into the view names the view
-- itself and no column; a place polyglot follows to no table has a row `basis` 'not read'.
CREATE TABLE gloss_model.column_edge (thing STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, kind VARCHAR), column_name VARCHAR, basis VARCHAR, made_by VARCHAR,
                                      needs STRUCT(schema_name VARCHAR, part VARCHAR, object_name VARCHAR, kind VARCHAR), in_column VARCHAR);
