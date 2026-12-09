-- The graph of the lake, worked out once and read by every step of the passes and by the answer: who names whom
-- (gloss.edge), and who reads whom through any number of views (gloss.reads). Made again only after a pass that
-- wrote or dropped a row view.
CREATE OR REPLACE TEMP TABLE _gloss_edge AS FROM gloss.edge;
CREATE OR REPLACE TEMP TABLE _gloss_reads AS
WITH RECURSIVE r AS (
  FROM _gloss_edge
  UNION
  SELECT r.schema_name, r.part, r.object_name, e.in_schema, e.in_part, e.in_object
  FROM r JOIN _gloss_edge e ON e.schema_name = r.in_schema AND e.part = r.in_part AND e.object_name = r.in_object)
FROM r
UNION ALL
SELECT schema_name, part, object_name, schema_name, part, object_name FROM gloss.object WHERE live AND kind = 'view' AND schema_name <> 'gloss';
