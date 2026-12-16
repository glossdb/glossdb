-- Of the calls given (`["<schema>", …, "<name>"]`, as written) those of something that is no function of the engine.
SELECT c->>-1 AS name FROM (SELECT unnest(from_json($1, '["JSON"]')) AS c) WHERE lower(c->>-1) NOT IN (FROM gloss_model.function);
