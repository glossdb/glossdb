-- A step that could not run: stored as its result, with the engine's error. Red, not a stop.
INSERT INTO gloss.result VALUES (getvariable('kind'), getvariable('schema_name'), getvariable('part'), getvariable('object_name'),
                                 '', CASE getvariable('kind') WHEN 'measure' THEN 'row_count' ELSE 'rows' END, NULL, getvariable('error'), getvariable('base'));
