# Kits

A kit packages the properties, functions and tests for one use
case, as a SQL script of glossql statements. A kit adds vocabulary and
reads. It does not add grammar.

## The kits that ship

| Kit | From | Adds |
|---|---|---|
| `core` | glossdb | review decisions, load-query approvals and apps as annotations; the views `open_questions`, `review_decisions`, `view_definitions`, `ranked_annotations` |
| `lineage` | the extension | `lineage(dataset)`, the lineage as one relation; the read functions a function's body reads through: `annotations()`, `results()`, `definition()` |
| `kpi` | the extension | `meaning`, `entity`, `role`, `additivity`, `unit`, `dimension`, `conventions`; `column_profile()`, `outlier_profile()`; the `value_entropy` detector |
| `quality` | the extension | detection of relationships, hierarchies, derivations and duplicate definitions; `relationship_coherence()`, `additivity_evidence()`, `temporal()`; the `rate_tolerance` detector |
| `views` | glossdb | `view_summary()`, `view_kinds()`, `metric_series()`, `series_axes()`, `view_tests()`, `fact_values()`, `semantic_model()`, `lineage_events()`, `find()`, `tag_statement()`; `time_grains`, `validity`; the built-in tests on each served view, on each metric and on each rule view |
| `goals` | glossdb | `results_due()`, `results_moved_since()`, `load_changes()` and `next` |

The server loads them at each start, in this order, then the add-on
kits it is told to load. A kit the lake already recorded with the same
text runs nothing. The extension also ships `spatial`, a small example
the server does not load.

```sql
SELECT name, statements, loaded_at FROM main.kits;
```

## Write a kit

Statements in order: properties, then functions, then the tests that
name both.

```glossql
DECLARE PROPERTY currency WITH $${
  "type": "object", "required": ["value"],
  "properties": {"value": {"type": "string", "pattern": "^[A-Z]{3}$"}}
}$$ AS FACT ON COLUMN WHEN unit = 'money';

DECLARE TEST currency_test ON currency BY (AGENT, HUMAN) DETECTOR value_entropy THRESHOLD 0.7;

DECLARE PROPERTY unit_check WITH $${
  "type": "object", "x-subject": "metric",
  "properties": {"applicable": {"type": "boolean"}, "breach_rate": {"type": ["number", "null"]},
                 "finding": {"type": ["string", "null"]}, "fix": {"type": ["string", "null"]},
                 "tolerance": {"type": "number"}, "basis": {"type": "string"}}
}$$ AS FACT ON TABLE;

DECLARE FUNCTION unit_check FOR GLOBAL AS $$
  WITH v AS (SELECT view, value_column FROM main.view_summary() WHERE view = split_part($subject, '.', 2)),
  u AS (SELECT count(*) AS n FROM main.glossary g, v
        WHERE g.subject = $subject || '.' || v.value_column AND g.property = 'unit')
  SELECT true AS applicable,
         CASE WHEN u.n > 0 THEN 0.0 ELSE 1.0 END AS breach_rate,
         CASE WHEN u.n = 0 THEN 'the value of ' || split_part($subject, '.', 2) || ' has no unit' END AS finding,
         CASE WHEN u.n = 0 THEN 'annotate unit on the value column' END AS fix
  FROM u
$$ RETURNS unit_check;

DECLARE TEST unit_stated_test ON unit_check BY (AGENT, HUMAN) DETECTOR rate_tolerance THRESHOLD 0.0;
```

- **A property** (`DECLARE PROPERTY`) has a JSON Schema and a kind:
  `AS FACT` for a value someone states, `AS MEASUREMENT` for a
  function's result; a view's name is declared by its first definition. `ON` names the assets
  it applies to: `DATASET`, `TABLE`, `COLUMN`, `RELATIONSHIP`,
  `SOURCE`.
- **A condition** makes a property required only where it applies:
  `WHEN role = 'measure'` by another property's value, `WHEN TYPE =
  'GEOMETRY'` by the column's type.
- **An expectation** is a `FACT` property that a function returns
  and a test scores, without `x-subject`. It is set where someone
  annotates it, and is not required on the other assets:
  `tested_properties()` lists these, and `next` counts each on the
  assets that carry it.
- **A function** with `RETURNS` is a kit's machinery: one stored
  result per asset, computed again when what it read changed. Its body
  is one SQL query. A query an agent keeps is a view, not a function. `$subject` is the asset it runs over, and
  `subject_column($subject)` is that column as a relation with one
  column `v`. The result is validated against the property's schema
  and stored. It is served again while the tables and catalog tables
  it read are unchanged.
- **A detector** is a function without `RETURNS`. It reads the test's
  `annotations` and returns `subject`, `state`, `score`. `$threshold`
  is the test's.
- **A test on each view.** `"x-subject": "view"` on the property
  marks a test the server expects on each served view (a table view, a
  single value, a metric) and runs itself: after the view is defined, after
  something its check reads is annotated, and after a load of a table
  it scans. `"x-subject": "metric"` marks one it expects on each
  metric alone, as here: a check on the measure. Its function runs
  over `<dataset>.<view>`. `"x-subject": "rule"` marks one it expects
  on each rule view (`rule_check`). Before it, the server computes the results
  its body reads (`results(...)`) at the place it names.
  `"x-subject": "table"` marks one it expects on each loaded table,
  run over `<dataset>.<table>` after a load (`grain_check`).
  With `"x-set-by"`, it is expected where an agent or a person
  annotated that property on the table or one of its columns, and on a
  plain view the same way.
  `"x-subject": "relationship"` marks one it expects on each declared
  relationship, run over the relationship.
  `"x-subject": "dataset"` marks a check on the dataset as a whole that
  an actor runs: the server expects it nowhere and `next` asks for no
  annotation of it, and a person accepts a result with a `tolerance`
  on the dataset, as for the views' checks.
- **Rows in `next`.** A kit adds rows to `next` through its tests and
  its stored results, and through nothing else. A test that is not
  green is a row: `must` where it is red, `should` otherwise, but a
  `yellow` test whose check ran, is current and returns no `fix`: it
  has nothing to check, and running it again changes nothing. A check
  that returns `finding` and `fix` has them served as the row's `open`
  and `statement`. A result about the dataset or a view that no test
  on the view runs is one an actor runs: the server does not compute
  it, and once it is out of date it is a `should` row with the
  statement that computes it again. A function nobody ran is no row. A kit adds no
  other code for this, and `next` names no kit.

## Load a kit

```glossql
FROM glossql_kit('/opt/kits/billing/kit.sql');
```

`glossql_kit` runs the script one statement at a time and returns one
row per statement with its outcome. A failing statement stops the
load; the ones before it stay. The load is recorded in `main.kits`, and its
tests show as `kit:<name>` in `view_tests()`. An agent without access
to the server's files sends the same statements through the tool.

Loading again does nothing for unchanged declarations. A changed
property that already has annotations is refused.

## Add-on kits

An add-on kit is a folder: `kit.sql`, its manifest `kit.json`, its
suite `kit.test` and its skill page `SKILL.md`. The add-on kits of
glossdb are in the `glosskits` repository, one folder each. The server
loads the folders it is told to, after its own kits, in that order:

```sh
glossdb --workspace ./ws --kit-folders ../glosskits/harmonise
```

The manifest names the kit, its version and the kits it requires:

```json
{"name": "harmonise", "version": "0.1.0", "requires": ["kpi", "quality", "views"]}
```

- `name` is the folder's name: the lake records a kit by its folder.
- `requires` names kits loaded before it: the server's own (`core`,
  `kpi`, `quality`, `views`, `goals`) or an add-on named earlier. One
  that is not stops the start.
- The server serves `SKILL.md` as `skill://<name>/SKILL.md`, beside its
  own skills.

| Add-on | Adds |
|---|---|
| `harmonise` | several systems of record made comparable: `maps_to`, the common column a source column delivers and the factor to the common unit; `value_profile` at each load; `peer_test`, each table's mapped columns against their peers; `load_test`, against the load before; `peer_keys_test`, the grain and the relationships a peer table states, handed in this table's names; `contract_test`, a target view's data contract |

## Test a kit

The server's kits each have a suite beside them, `kits/<kit>/kit.test`,
in DuckDB's sqllogictest form. `cargo test -p glossdb-duck` runs them,
and the suite of each add-on kit in `../glosskits` where that checkout
is beside this one. In an add-on's suite `{KIT}` is its folder.

## Teach the kit

An agent needs to know what the kit's words mean and in what order to
work. That text is a skill under `skills/`, served to agents over
MCP: the skill's `SKILL.md`, or a page under its `references/`. Its
fenced examples are parsed and bound by the suite.
