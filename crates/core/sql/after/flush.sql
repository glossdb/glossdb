-- The ledger's inlined rows go to one file per table. After the loop, outside any transaction.
CALL ducklake_flush_inlined_data('lake', schema_name => 'gloss');
