-- Generates the row that keeps what was read from a view at the door, in the metadata of its source or contract:
-- the statement as sent, the view's columns as the engine gives them now, the tables and views its query names
-- with their place in the lake, and what polyglot's analysis read. Not a measurement: it is what the caller
-- said, and the lake keeps a view's text only as the engine writes it out again.
SELECT 'INSERT INTO ' || gloss.sql_name(getvariable('schema_name'), '_gloss', 'reading')
       || ' SELECT getvariable(''part''), getvariable(''object_name''), getvariable(''statement''), '
       || '(SELECT json_group_array(json_object(''name'', column_name, ''type'', column_type)) FROM (DESCRIBE FROM '
       || gloss.sql_name(getvariable('schema_name'), getvariable('part'), getvariable('object_name')) || ')), '
       || 'getvariable(''reads'')::JSON, getvariable(''reading'')::JSON' AS run;
