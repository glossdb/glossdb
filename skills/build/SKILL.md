---
name: build
description: Build an output in the lake from sources, so that a person can sign it and other agents can answer from it - loads, views, stated facts, filters, checks, questions for what only a person knows. Use when asked to produce a table, a report or a dataset from files or tables.
---

# Build

The owner of an output signs it, and other agents answer from it. They
have the lake and nothing else: not you, not your notes. An auditor may
ask of any value which assumptions are in it, who stated each, why and
since when. What is in the lake as a stated fact, a check or a question
is there for them. What is only in your report is not.

Read `doc://glossdb/reference.md` before the first write.

## The target comes first

Build to what was agreed: a data contract, a schema whose outputs are
views and whose terms are stated facts (`gloss.term`). Where no
contract is agreed for what you were asked to build, agree one first:
the skill `agree`.

Everything has its place:

- a source is a schema of its name; the views that read its files are
  in `<source>._build`, its tables lie in `<source>`, as delivered;
- a contract's outputs are views in `<contract>`, over the sources'
  tables;
- a check lives in the `_checks` of what it watches: a rule of the
  output in `<contract>._checks`, a rule on a delivery (a missing
  month, a new code) in `<source>._checks`.

## The order of work

1. **Load what the target needs, and no more.** One build view per
   file, with its `key` where the file has one. The build view selects,
   names and types columns; joining and the rules of the business come
   after, in the contract. Look at the file in a `read` call first (the
   skill `explore`): a column of numbers or dates that would stay text
   is typed in the build view, as the skill `quality` says.
2. **Shape in the contract's views, over the sources' tables.** A view
   is not stored: it shows the sources as they stand.
3. **Whatever shapes a value is a stated fact.** A unit, which rows
   are in and which are out: what the data does not show and its owner
   could decide otherwise. State it on the column or the view it
   belongs to, with a property of `gloss.property`; add a row there for
   a property of your own. What a read of the data shows is not
   repeated as a fact.

   **Measure before you join or fill.** A column of the output is
   filled from a source column that holds its values, or through a
   table that relates the two. Measure it:
   `gloss.value_overlap('<schema>.<table>', <column>, '<schema>.<table>', <column>)`
   says how far two columns hold the same values. Where a source's
   values are not the contract's values and no delivered table relates
   them, the source does not deliver that column. Do not bridge the two
   with rules of your own (keywords, patterns, a list you typed): that
   states a link the data does not hold. Leave the column empty, say
   what you measured, and ask the owner where the value comes from.
4. **State the filters, and write the checks filters cannot say.** A
   list of codes is `allowed_values`, a column that is never empty is
   `required`, a smallest or largest possible value is `minimum` or
   `maximum`, the form of a text is `pattern`, a reference to another
   table is `references`: on the source's column as much as on the
   output's. Write a check for every other rule the target requires: a
   key that must stay unique, a total that must agree between two tables, a month that must
   not be missing. The skill `quality` has the forms.
5. **Read each call's answer.** `state_after_call` is the state of what
   the call touched: the checks, the filters broken, the facts not
   understood, the views the engine no longer accepts. A check that
   finds rows is either a fault in the data, to be reported, or a rule
   that is wrong, to be asked about. Do not change a rule to make it
   green. A view that is broken is yours to repair in the next call.
6. **State what you assume, and ask where the answer matters.** A fact
   you state without a person's word is an assumption
   (`basis = 'assumed'` in `gloss.term`). A person's time is short: a
   question they could not have answered differently teaches nothing
   and hides the ones that count. Before you put a fact to a person,
   ask three things of it, in this order:
   - **Can the data, or a document you hold, settle it?** Then settle
     it and state it, with what you read as its reason. Do not ask.
   - **Does a result someone relies on change with the answer?** A
     column of an output, a term of the contract. Where nothing
     changes, state it and go on.
   - **Would a filter or a check show it if it were wrong?** Then
     state it and do not ask.

   What is left is a person's to decide. Put it as a question with the
   columns it concerns, what the data shows, and a form: the fields to
   settle, each with its choices and, as its `default`, what you
   assume. State the assumption you work with as a fact, call `ask`,
   and go on when they answered.

   This is how the work is shared, not a gap in yours. You propose and
   build; the people who own the data decide what only they know. Where
   nobody answers now, go on with the assumption you stated. The
   question waits in the lake with your proposal. Name in your report
   what waits and what depends on it.

## When a person has answered

```sql read
SELECT question_id, q.subjects, q.question, d.answer, d.value, d.note
FROM gloss.decision d JOIN gloss.question q USING (question_id);
```

Where an answer corrects your assumption, change the stated fact, and
the view where it reads it. Every fact an answer settles, corrected or
confirmed, names that decision (`"decision": "<question id>"`).

## Done

Go through this list before you close. Each line is a read.

- **Every column of the output has a meaning, and a filter or a check
  where its values could go wrong at the next load.** Read
  `gloss.term` for the contract: a column that is only copied still has
  a type, a range or a list of codes to hold.
- **Every assumption is stated, and those that matter are asked.**
  `gloss.term` where `basis = 'assumed'`.
- **What waits for a person is in the report.** `gloss.question_open`.
- **No rule lives in a query alone.** Read your views once more: a
  number, a list of codes or a condition written into one is a fact to
  state on the column it shapes.
- **The state is read once more, whole.** Run the query of each check
  (`sql` in `gloss.check_state`), read the row views of the tables you
  filled, and `gloss.column_gone` and `gloss.fact_shape`.

Then close with a short report: what was built, the properties you
added and why, what the checks found, and what a person must decide.
