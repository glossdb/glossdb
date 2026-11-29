# The plan

glossdb builds a company's data intelligence layer. Its five
functions are the frame for what a person looks at: integration,
metadata, quality, governance, lineage. The work on it is of four
kinds: integrate, describe, test, review.

This file is the frame. A plan holds what is open on a long-term
mission. What is built is in `docs/`; a small, valid item is an issue
(`glossdb/glossdb`); an idea with no customer and no measurement is
not kept.

| Mission | Plan |
|---|---|
| What an agent keeps: views and their kinds; what is open on them | `views.md` |
| A result is current or computed again, by one mechanism | `dependencies.md` |
| The layer and its kits: the cut between glossql, the kits and the server, the packaging, the one list of steps | `kits.md` |
| glossdb works with the platform that is there: dbt, semantic models, lakes, the workspace as code | `platform.md` |
| Access per user | `gate.md` |
| What glossval measures | `evaluation.md` |

## Direction

glossdb is a framework for data intelligence: an actor states what the
data is, glossdb measures the data at each load and compares. A
comparison is with what was stated, with the load before, or with the
peers of other systems. Something is red only against a statement or
an acceptance by a person; a measured fact is shown as a fact. Stating
a property makes something answer at once. Metrics, data apps, `plan`
and `outlook` are add-ons on that layer.

The lean lineage is merged in both repositories: per view column the
loaded columns it is computed from, with no expression text. The
harmonise kit is the first add-on kit in `../glosskits`, loaded by
path (`kits.md`).

The order of work, agreed with the project lead:

| # | What | Plan |
|---|---|---|
| 1 | The clean-up and the cut: the steps of the kits plan | `kits.md` |
| 2 | glossval tests of other shapes than the five cases: many tables, several systems, a reload. The texts are shown to the project lead first | `evaluation.md` |
| 3 | Governance: who owns an asset, who decides, who may use it, beyond accepting a count of rows | to be shaped; access is `gate.md` |
| 4 | A simulated collaboration: an agent and the project lead work through a complex dataset | |
| 5 | Data intelligence apps on the add-ons | |

## Open outside the missions

| Kind of work | Element | When | Issue |
|---|---|---|---|
| Integrate | The rejected lines of a CSV load are readable | | #255 |
| Integrate | Spreadsheets, documents and search as sources | When a customer brings the data | |
| Describe | Citations to documents on tables, columns, relationships and metrics | With documents | #220 |
| Test | A recompute rule: a measure that does not sum from its members is recomputed, not summed | | #41 |
| Review | A review decision made inside the chat | With the hosted trial | #20 |
| None of the four | The hosted trial: the platform is `../glossdeploy`'s. The server needs a check of the token's organization, extra allowed hosts, and an upload page in the console | When the trial is scheduled | |

Housekeeping: #241 (a CSV load with `null_padding`), #60 (an
infrastructure error's text reaches the client), #56 (Tera 2 for the
app pages).

## Loose ends

| What | Where | When |
|---|---|---|
| A property that carries a test's expectation is required only where it is annotated | the extension (`SPEC.md` §5), six console frames | open |
