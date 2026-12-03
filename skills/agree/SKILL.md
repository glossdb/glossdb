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
  table directly in it is an output. Its steps live in its part
  `_build`, its checks in `_checks`; a source is a schema of its own.
  Create the three together: `<contract>`, `<contract>._build`,
  `<contract>._checks`.
- **Its tables are declared first**, empty, with the agreed columns and
  types: `CREATE TABLE <contract>.<table> (<column> <type>, …)`. The
  build fills them later.
- **Its terms are stated facts**, each where it belongs: on the schema
  what holds for the whole contract, on a table what one row is and its
  key, on a column what it means. `gloss.contract_item` lists them, with
  where each is stated and whether a contract is open without it.

## The order of work

1. **Look**, as far as a proposal needs: which sources there are, what
   they hold (the skill `explore`). Do not load what you may not need.
   Propose a term the data can hold: before you call a column
   `required` or give it `allowed_values`, read how often the source is
   empty there and which values it holds.
2. **Propose, do not interview.** The owner answers what you ask and
   does not volunteer the rest. A good question carries a proposal they
   confirm or correct: the tables, what one row is, the key, and every
   column by name with its type and meaning. Ask what is missing, too:
   which columns their readers use that the proposal leaves out. A
   column the question does not show is one the owner did not see. The
   owner's readers use the names the owner gives.

   A question carries what you propose, so the owner answers by
   confirming or changing it, not by writing:
   - a table and its columns: declare the table, state what you know
     of it and of each column, and put it before the owner as it stands
     (`proposal`, the table's name). They keep, leave out or rename
     each column, remark on it and say what is missing. One question
     per table;
   - a fork is a form (`form`) of one choice field, your proposal its
     `default`; a yes or no is one `boolean`;
   - a list of values to confirm (the values of a code) is a field of
     several choices with your proposal ticked;
   - a value you assume (a unit, a rate, a refresh) is a field with
     the value as its `default`.
   Every question already lets the owner write a remark. Keep a form
   short enough to read.

   The owner's time is what this costs. The card shows in full only
   what they have not seen: a column they saw and left as it was is
   folded away when the table comes back, and so is a column of
   another table that has the same name and states the same. So:
   - where several tables share columns, put one table before the
     owner first, apply their answer to every table that shares those
     columns, and only then propose the others;
   - state the same thing the same way in every table, word for word;
   - after a correction, change what they asked for and nothing else,
     and put the table back once.
3. **Write the proposal into the lake** in one call: the schema, its
   comment, each table and the comments on it and its columns. Then put
   the questions (`gloss.question`), several in one call, and call the
   tool `ask`: it puts them before the owner, who answers there. `subjects`
   lists everything the question puts before the owner: the schema,
   each table, each column; a `proposal` covers its table and that
   table's columns by itself. A decision agrees the terms of the subjects
   its question names and no others; a question on a table says nothing
   about its columns.
4. **State what was agreed.** When the owner has answered, read their
   decisions (`gloss.decision`: `value` holds the fields, `note` what
   they wrote beside them) and write each comment again as agreed, with the decision it rests on (`decision`).
   Where the terms of one comment rest on different decisions, name
   one per property: `"decision": {"<property>": "<id>"}`. Where the
   answer changes a column or a type, change the table; a table the
   answer renames or drops is dropped, not left beside the new one.
5. **Read what is open**: `SELECT * FROM gloss._checks.item_open`. It is a
   check, so each call's result counts it. A term the owner could not
   settle stays open with your proposal stated; say so in the report.

**A contract is agreed by its owner looking at it.** You propose it,
they confirm or change it, you adapt. That holds too where the owner
handed over what they want as a document: a file, a table of columns,
a mail. State its terms with the document as their reason and put the
table before the owner as you understood it (`proposal`). What they
then see is your reading of their document, the types you chose and
what you added where it was silent. Until they have looked, the terms
are stated and not agreed. That is the normal state of a contract in
work, and no fault of it: build on it, and say in your report that
the owner's look is outstanding. Where the owner is not there now, do
the same and go on (the skill `build`, step 6).

From then on a term is the owner's. You change it only with a newer
decision of theirs; so does the build, which may not drop or retype an
agreed column.

## Then build

The skill `build` takes it from here. Each table of the contract gets a
view in `<contract>._build` that returns its columns with their types and names the table
(`table` in the view's comment): the server fills the declared table.
`gloss._checks.table_not_built` lists the tables nothing fills yet. Each
rule under `quality` becomes a check in `<contract>._checks`, with the
severity the owner gave it: how much a broken row matters to them,
`minor`, `major` or `critical`.

Where the build shows that something cannot be had as agreed, ask the
owner and change the term; do not leave the gap. This holds for a check
too. Rows that break an agreed term are a fault of the data or a term
that asked too much, and the owner says which. When they accept the
rows (lines without a date are kept, a rounding difference is fine),
state the term as they now decided it and write the check to that
term. A check that is red on rows the owner accepted tells its reader
of a fault that is none.

## Done

An agreed contract is not the output. Where an output was asked for, go
on to the build in the same piece of work; stop after the agreement
only where the agreement alone was asked for.

The terms of the contract itself (purpose, usage, owner and the rest
on the schema) need the owner's word like any other: put them in a
form, one field per term with your wording as its `default`, in a
question that names the schema.

`gloss._checks.item_open` and `gloss._checks.table_not_built` are green, or what
is left is in your report with the reason. Close with the contract in
five lines and what a person still has to decide.
`SELECT document FROM gloss.odcs WHERE contract = '<contract>'` is
the contract as a document of the Open Data Contract Standard.
