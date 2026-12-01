---
name: agree
description: Agree a data contract with the owner of an output before anything is built - the tables they get, each column's name, type and meaning, the rules it must hold, who owns it and how fresh it is. Use when asked for an output and no contract for it is agreed yet, or when an agreed one has to change.
---

# Agree

What you work towards is a data contract: what the owner of an output
gets, in terms they agreed. The sources, the mapping and the checks
follow from it. The owner knows what they need; the data shows what can
be had. Bring the two together before you build.

Read `doc://glossdb/reference.md`, "A data contract", before the first
write.

## What a contract is here

- **A schema of the lake.** Its name is the contract's name. Every
  table in it is an output; loads and steps live in other schemas.
- **Its tables are declared first**, empty, with the agreed columns and
  types: `CREATE TABLE <contract>.<table> (<column> <type>, …)`. The
  build fills them later.
- **Its terms are stated facts**, each where it belongs: on the schema
  what holds for the whole contract, on a table what one row is and its
  key, on a column what it means. `contract.item` lists them, with
  where each is stated and whether a contract is open without it.

## The order of work

1. **Look**, as far as a proposal needs: which sources there are, what
   they hold (the skill `explore`). Do not load what you may not need.
2. **Propose, do not interview.** The owner answers what you ask and
   does not volunteer the rest. A good question carries a proposal they
   confirm or correct: the tables, what one row is, the key, the
   columns with their names, types and meaning. The owner's readers use
   the names the owner gives.
3. **Write the proposal into the lake** in one call: the schema, its
   comment, each table and the comments on it and its columns. Then put
   the questions (`gloss.question`), with the schema, table or column
   each is about in `subjects`. Several in one call.
4. **State what was agreed.** When the owner has answered, write each
   comment again as agreed, with the decision it rests on (`decision`).
   Where the terms of one comment rest on different decisions, name
   one per property: `"decision": {"<property>": "<id>"}`. Where the
   answer changes a column or a type, change the table.
5. **Read what is open**: `SELECT * FROM contract.item_open`. It is a
   check, so each call's result counts it. A term the owner could not
   settle stays open with your proposal stated; say so in the report.

From then on a term is the owner's. You change it only with a newer
decision of theirs; so does the build, which may not drop or retype an
agreed column.

## Then build

The skill `build` takes it from here. Each table of the contract gets a
view that returns its columns with their types and names the table
(`table` in the view's comment): the server fills the declared table.
`contract.table_not_built` lists the tables nothing fills yet. Each
rule under `quality` becomes a check. Where the build shows that
something cannot be had as agreed, ask the owner and change the term;
do not leave the gap.

## Done

`contract.item_open` and `contract.table_not_built` are green, or what
is left is in your report with the reason. Close with the contract in
five lines and what a person still has to decide.
`SELECT document FROM contract.odcs WHERE contract = '<contract>'` is
the contract as a document of the Open Data Contract Standard.
