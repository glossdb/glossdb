-- What DuckLake does not record, kept in memory beside the lake and seen by every connection: who reads whom, the
-- columns of views, and which column is made from which. Nothing DuckLake records is copied here. It is of now only, and made again at every start.
ATTACH ':memory:' AS gloss_model;
-- the snapshot the model was last brought up to, with the lake's version of its definitions then
CREATE TABLE gloss_model.at (snapshot_id BIGINT, schema_version BIGINT);
-- per view, each name its text reads, as written: catalog, schema, name. A view's id stands for one text: a
-- replaced view has a new id. Whom a name means is found when read (gloss._lib.edge): what it names may be replaced.
CREATE TABLE gloss_model.edge (view_id BIGINT, c VARCHAR, s VARCHAR, n VARCHAR);
-- per view, its columns as the engine binds it. A view the engine does not accept has none.
CREATE TABLE gloss_model.column (view_id BIGINT, column_order BIGINT, column_name VARCHAR, column_type VARCHAR);
-- per view, each of its columns with the columns of what it names that its value is made from (`basis` 'value',
-- `made_by`: direct, expression, aggregation, …) and, with no column name, the columns that decide which rows it has
-- (`basis` 'rows', `made_by`: join, filter, group, …), as polyglot-sql reads its text (gloss._lib.step). One step:
-- the names are of what the view's text names. What is made from constants written into the view names the view
-- itself and no column; a place polyglot follows to no table has a row `basis` 'not read'.
CREATE TABLE gloss_model.column_edge (view_id BIGINT, column_name VARCHAR, basis VARCHAR, made_by VARCHAR,
                                      in_schema VARCHAR, in_part VARCHAR, in_object VARCHAR, in_column VARCHAR);
