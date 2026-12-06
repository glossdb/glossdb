-- The newest snapshot this process committed. NULL before its first commit.
SELECT id::BIGINT AS snapshot FROM lake.last_committed_snapshot();
