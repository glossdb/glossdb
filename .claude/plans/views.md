# Views plan: what an agent keeps

Everything an agent keeps is a view, and its kind says what it is for:
none (a kept query), `table`, `value`, `metric` (served), `rule` (its
rows break a rule). That is built and described in
`docs/usage/views.md`. This plan holds what is open on it.

## Open

| Element | Risk | What it touches | When |
|---|---|---|---|
| Agents write rules that restate the contract and none that checks magnitude, units or continuity across sources. Where several systems deliver the same thing, the harmonise kit answers from a stated mapping (`kits.md`); on one system nothing points an agent there | Medium: touches the levels of `next`, which are on hold | `next`, the MCP text, the entry skill | The project lead decides the shape |
| `next` says "no view is served" as a must on a dataset that holds only kept views or only mappings | Medium | `next`, the levels | With the row above |
| A kept view is not compared between loads: a profile that grows a row (a new unit, a new code) is not a row of `next` | Medium | the views kit | After glossval tests of other shapes |
| `find()` matches a view on a column it reads only through another view | Low | the views kit, the lean lineage | Before a query log |
| A view defined with DuckDB's own `CREATE VIEW` in a dataset is not taken up | Medium | the statement hook | `gate.md` |
| The console lists kept views nowhere of their own | Low | the console | |
| A rule view's scanned columns get a column profile computed, as a served view's do | Low: measure the cost first | `results_due()` | |

## An idea, not scheduled

The columns a statement reads are the key to what is known. From
DuckDB's plan the server knows which columns a query reads, so a
result can come back with what is stated and measured about those
columns (unit, meaning, peers, profile, the rules that touch them),
and the queries an agent ran can be found by column beside the kept
views. Inspiration: procedural graphs (the few next steps around where
the agent is, tuned from runs) and HATEOAS (a result carries its next
steps). To discuss with the project lead once the harmonise kit
stands; read access follows `gate.md`.

## Measured

- The glossval round on views (15 builds): 77 rule views, each with a
  meaning, no `DECLARE TEST`, no function. 56 of 59 rules on the
  contract cases restate the contract and stayed green. Rule views
  were red on 0 of 89 wrong columns. 3 of 1,237 ad hoc reads became a
  view.
- 81% of the decisions in finished views (a cast, a `CASE`, a filter,
  a lookup) have an earlier query on their source column.
- How agents move across columns, on 1,076 reads of 32 builds: a
  narrow read shares a column with the one before in 27%; 26% are the
  first look at their columns; a column is looked at again 3 reads
  later (median); one read in five touches more than 10 columns; 7% of
  decisions had no query behind them.

## Next issue

The first row, once its shape is decided.
