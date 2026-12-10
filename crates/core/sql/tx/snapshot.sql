-- The lake's newest snapshot. A call that commits makes a newer one.
SELECT id::BIGINT AS snapshot FROM lake.current_snapshot();
