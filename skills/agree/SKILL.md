---
name: agree
description: Agree a data contract with the owner of an output before anything is built - the outputs they get, each column's name, type and meaning, the rules it must hold, who owns it. Use when someone asks for a table, a report or a dataset.
---

# Agree

What you work towards is a data contract: what the owner of an output
gets, in terms they agreed. The sources, the mapping and the checks
follow from it. The owner knows what they need; the data shows what can
be had. Bring the two together before you build.

The craft for this job, with the statements, is `skill://practice/SKILL.md`, sections 3 and 7. Read it
before you look at data, join it, sum it or check it.

## Who you work with

**The owner of the output.** They know what they need and what it is used for, and
they agree the contract by looking at it. Their time is what this costs.

## What is yours

Bringing together what the owner needs and what the sources can give: the proposal,
shown on the real data, with every term stated and what it rests on. What a term
means for the owner's business is theirs to confirm or change.

Read `doc://glossdb/reference.md`, "A contract", before the first write.

## What a contract is here

- **A schema of the lake.** Its name is the contract's name. Each view
  directly in it is an output. Its checks live in `<contract>._checks`.
  A source is a schema of its own.
- **An output is a view** over the sources' tables, with the agreed
  columns, names and types. It costs nothing to make and to change, so
  the proposal is the view itself.
- **Its terms are stated facts**, each where it belongs: in
  `<contract>._gloss.schema_comment` what holds for the whole contract (purpose,
  owner), on a view what one row is and its key, on a column what it
  means and the filters it must hold. `gloss.facts('<contract>')` lists them with what
  each rests on: `decided` (a person's decision), `measured` (a filter
  the lake counts) or `assumed`.

## The order of work

1. **Look**, as far as a proposal needs: which sources there are and
   what they hold (the skill `explore`). Propose a term the data can
   hold: before you call a column `required` or give it
   `allowed_values`, read how often the source is empty there and which
   values it holds.
2. **Propose, do not interview.** The owner answers what you ask and
   does not volunteer the rest. A good question carries a proposal they
   confirm or correct: the outputs, what one row is, the key, and every
   column by name with its type and meaning. Ask what is missing, too.
   A column the question does not show is one the owner did not see.

   An output is read as figures: a measure, by dimensions, over time. So a proposal
   settles, for each output, what one row is, its key and its time column, and for
   each measure what counts into it and what does not, its unit, how it adds up
   (`additivity`), and by which dimensions and periods the owner reads it. Ask the
   owner what they do with the output, and compute two or three of those figures
   yourself from the proposal before you put it to them. A term nobody settled shows
   there: where you had to choose between two columns or decide what a word means to
   get a figure, that choice is a question.
   The owner's readers use the names the owner gives.

   A question carries what you propose, so the owner answers by
   confirming or changing it, not by writing:
   - an output and its columns: make the view, state what you know of
     it and of each column, and put it before the owner as it stands
     (`proposal`, the view's name `<contract>.<output>`). They keep,
     leave out or rename each column, remark on it and say what is
     missing. One question per output;
   - a fork is a form (`form`) of one choice field, your proposal its
     `default`; a yes or no is one `boolean`;
   - a list of values to confirm is a field of several choices with
     your proposal ticked;
   - a value you assume (a unit, a rate) is a field with the value as
     its `default`.
   Every question already lets the owner write a remark. Keep a form
   short enough to read.

   The owner's time is what this costs. The card shows in full only
   what they have not seen: a column they saw and left as it was is
   folded away when the output comes back. So:
   - where several outputs share columns, put one before the owner
     first, apply their answer to every output that shares those
     columns, and only then propose the others;
   - state the same thing the same way in every output, word for word;
   - after a correction, change what they asked for and nothing else,
     and put the output back once.
3. **Write the proposal into the lake** in one call: the schema, its
   comment, each view and the comments on it and its columns. Then put
   the questions, several in one call, and call the tool `ask` with the
   contract as its `schema`: it puts
   them before the owner, who answers there. `subjects` lists
   everything the question puts before the owner: the schema, each
   output, each column.

```sql
INSERT INTO <contract>._gloss.question (question_id, subjects, question, proposal)
VALUES ('<question id> output', [['<contract>', '<output>']], '<Is this the output you need?>', '<contract>.<output>');
```

4. **State what was agreed.** When the owner has answered, read their
   decisions (`<contract>._gloss.decision`: `value` holds the fields or what they
   changed, `note` what they wrote beside them). Where the answer changes a column or
   a type, change the view. A term the owner settled names their decision:
   `"decision": "<question id>"` in the comment of the table or column the question was
   about. A decision reaches what its question asked and no further: the owner looking
   at an output settles which columns it has and what they are called, and nothing you
   stated on them. What a term means, which rows count, a unit, a limit: each is a
   question of its own about that column, and it is decided when they answered that.
5. **Read what is open**: `gloss.facts('<contract>')` where neither `decided` nor `measured` holds, and
   `gloss.open_questions('<contract>')`. A term the owner could not settle stays open
   with your proposal stated; say so in the report.

**A contract is agreed by its owner looking at it.** You propose it,
they confirm or change it, you adapt. That holds too where the owner
handed over what they want as a document. State its terms with the
document as their reason and put the output before the owner as you
understood it. Until they have looked, the terms are stated and not
agreed. That is the normal state of a contract in work: build on it,
and say in your report that the owner's look is outstanding. Where the
owner is not there now, do the same and go on.

From then on a term is the owner's. Change it only with a newer
decision of theirs.

## Then build

The skill `build` takes it from here. Each rule the owner named becomes
a filter on a column or a check in `<contract>._checks`, with the
severity the owner gave it: `minor`, `major` or `critical`.

Where the build shows that something cannot be had as agreed, ask the
owner and change the term; do not leave the gap. Rows that break an
agreed term are a fault of the data or a term that asked too much, and
the owner says which. When they accept the rows, state the term as they
now decided it. A check that is red on rows the owner accepted tells
its reader of a fault that is none.

## What you leave

A contract in the lake that its owner accepted, or that says their word is
outstanding. Accepting is the owner's act and theirs alone: the `ask` card shows the
contract below its questions with how it stands, and they accept it there. Until then
`gloss.contract` reads `draft`, whatever you state. Each term says what it rests on. An agreed contract is not the output:
where an output was asked for, go on to the build in the same piece of work.

Close with the contract in five lines and what a person still has to decide. The
contract as a document of the Open Data Contract Standard:

```sql read
SELECT document FROM gloss.odcs('<contract>');
FROM gloss.contract('<contract>');
```
