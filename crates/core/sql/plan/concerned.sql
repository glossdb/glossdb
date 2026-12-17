-- The sources and contracts the call concerns: those something of it was touched or dropped in, those it stated
-- something on, and those of what it reaches. Their facts are read once (plan/facts.sql); nothing is read of any other. A source or a contract is
-- a schema with its `_gloss`: a table in `main` is touched like any other and has no facts.
CREATE OR REPLACE TEMP TABLE _gloss_schema AS
SELECT schema_name FROM gloss.schemas WHERE part = '_gloss' AND schema_name <> 'gloss' AND schema_name IN (
  SELECT schema_name FROM _gloss_reached UNION ALL SELECT schema_name FROM _gloss_loaded
  UNION ALL SELECT schema_name FROM _gloss_touched WHERE (part, object_name) = ('_gloss', 'schema_comment') AND rows_changed
  UNION ALL SELECT schema_name FROM gloss._lib.named WHERE end_snapshot > getvariable('since') AND part <> '_gloss');
