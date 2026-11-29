# The server's kits

A kit is SQL the server loads at each start. It adds properties,
functions, tests and reads on the glossql language, and no
grammar. The language's `SPEC.md` and `grammar.ebnf` live with the
extension.

The load order is `core`, the extension's `lineage`, `kpi` and `quality`,
`views`, `goals`, then the add-on kits the server is told to load
(`--kit-folders`; the harmonise kit is one, in `../glosskits`). A kit the
lake already recorded with the same text runs nothing. The plan and outlook kits (forecasts, expected
ranges, plans, scenarios) are not shipped; they are at the tag
`before-cut`.
The answer to which step of a view left a row out (`branch_rows()` in the
extension) is not shipped either; it is at the same tag.

| Kit | Adds | Suite |
|---|---|---|
| `core` | the properties `review_decision`, `recipe_change`, `delivery`, `tags` and `app`, `app_page`, `app_frame`, `app_spec`, `app_release`; the views `current_dataset`, `ranked_annotations`, `agent_assumptions`, `review_decisions`, `open_questions`, `app_parts`, `app_releases`, `view_definitions`; `tested_properties()`, `fmt_number()`, `fmt_change()`, `null_markers()` | `core/kit.test` |
| `views` | `time_grains` and `validity`; `view_summary()`, `view_kinds()`, `metric_series()`, `series_axes()`, `fact_values()`, `view_tests()`, `semantic_model()`, `lineage_events()`, `find()`, `tag_statement()`; the tests `join_test` (stated validity dates) and `relationship_test` (a join with no declared relationship, and whether it repeats rows) on each view the dataset serves, `referential_integrity_test` on each declared relationship, `rule_test` on each rule view, `completeness_test` on each column of each view it serves, `measure_additivity_test` and `series_test` on each metric, `grain_test` on each loaded table whose `entity` states a grain, `closed_version_test` where it states `validity` too (its closed versions against the table as of the load before) (`key_repeats()`, which the harmonise kit's contract key reads too); a kit's test on each loaded table, and each plain view, that carries the property its check names, and on each declared relationship | `views/kit.test` |
| `goals` | `results_due()`, the results the server computes after a write: the tests on each view and what their checks read; `results_moved_since()`, the results a round of them left out of date, which the server computes in another round; `load_changes()`, what the newest load of each table changed; `load_modes()`, the newest load held against what its source sends (`delivery`, declared by the core kit); `next`, the open work of a dataset read from the states the catalog holds, each row with its level (must, should, could) and its kind of work, a kit's rows coming from its tests and stored results alone | `goals/kit.test` |

Each suite is in DuckDB's sqllogictest form and runs with `cargo test
-p glossdb-duck` (`crates/duck/src/sqllogic.rs`). A refusal is
asserted by its code, the word after `----`
(`docs/reference/interfaces.md`). What an agent learns about the
kits is in the skills under `skills/`, served over MCP.

How to write and load a kit: `docs/extending/kits.md`. Each read and
its columns: `docs/reference/reads.md`.
