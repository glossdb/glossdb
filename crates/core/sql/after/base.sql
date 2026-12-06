-- The snapshot this pass reads. Every result of the pass names it.
SET VARIABLE base = (SELECT id FROM lake.current_snapshot());
