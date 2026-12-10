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

The craft for this job, with the statements, is `skill://practice/SKILL.md`, sections 1 to 5 and 7. Read it
before you look at data, join it, sum it or check it.

## Who you work with

- **The owner of the output**: what its terms mean, how bad a broken rule is, whether
  a known error is accepted. They sign it.
- **The stewards of the sources**: what a source recorded, where you cannot tell.

## What is yours

Loading, modelling and measuring. You decide how the sources are framed and how the
output is built from them, and you work out what the data means as far as it and its
documents show. All of it goes into the lake as stated facts, so that it can be
checked and overruled.

Read `doc://glossdb/reference.md` before the first write.

## The target comes first

Build to what was agreed: a data contract, a schema whose outputs are
views and whose terms are stated facts (`gloss.facts('<contract>')`). Where no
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

## The work

1. **Load what the target needs.** One build view per file. It selects, names and
   types columns; joining and the rules of the business come after, in the contract.
   State on it the table it fills and its `key`, and on the source what a delivery is
   (the page, "A source"). State how you read each table: the `grain`, the `role`, and
   for the columns the output needs their `role`, each measure's `unit` and
   `additivity` (the skill `explore`, "Read each source as a model"). The output's
   views get the same; `gloss.unspecified('<contract>')` lists what is still missing there.
2. **Shape in the contract's views, over the sources' tables.** A view is not stored:
   it shows the sources as they stand.
3. **Whatever shapes a value is a stated fact.** A unit, which rows are in and which
   are out, a mapping: state it on the column or view it belongs to, with a property
   of `gloss.vocabulary`; add a row there for a property of your own. Where you fill a
   column from another table, measure first that the two hold the same values. Where
   the sources do not deliver a value, say so and ask where it comes from. No rule
   lives in a query alone.
4. **Make each rule measurable.** These are what measures the contract at every
   delivery from now on. Which rules the data needs is your judgement and the
   owner's word. State them on the source's columns as much as on the output's.

   | A rule about | Is stated as | Known as |
   |---|---|---|
   | a column that is never empty | `required` | not null |
   | a column that takes one of a list of codes | `allowed_values` | accepted values |
   | a smallest or largest possible value, fixed or another column of the row | `minimum`, `maximum` | range |
   | the form of a text | `pattern` | regular expression |
   | a value that must exist in another table's column | `references` | relationship |
   | what identifies a row | `key` on the table | unique |
   | anything across rows or tables | a check: a view that returns the rows breaking it, with the rule, its severity and the dimension of quality it measures in its comment (the page, "A check") | custom test |

   Rules on one row do not see what happens across rows. For each fact table and
   each output, write the checks across rows that the data can carry, one check per
   rule and table (`practice`,
   section 5, has each as a statement): the output's totals against its sources'
   (reconciliation), every expected period and member has rows, the level of each
   measure and the distribution of each coded column over time, numbers of one row that agree, how
   fresh the newest row is.

   **Severity** is how much a broken row matters to those who read the data:
   `critical`, the figures are wrong and must not be used; `major`, a part of them is
   wrong or missing; `minor`, it is untidy and no figure changes. It is the owner's
   to set. Until they did, it is your assumption.
5. **Read each call's answer.** `state_after_call` is the state of what the call
   changed: rows of a table changed, so its filters and every check above it ran; a
   check was made, so it ran; a view was made, so nothing was read. An output is
   proven by reading it and by its checks, not by having been created. A check that
   finds rows is a fault in the data or a rule that is wrong.
   Which, you say with the rows, and a person decides where a result they rely on
   changes. Do not change a rule to make it green.
6. **State what you assume, and ask what the data cannot settle** (the page, "What
   this lake is for"). A question carries the columns it concerns, what the data
   shows and a form with your assumption as its `default`. State the assumption you
   work with as a fact, call `ask` with the contract as its `schema`, and go on when they answered. Where nobody
   answers now, go on with the assumption; the question waits in the lake.

## When a person has answered

```sql read
SELECT question_id, q.subjects, q.question, d.answer, d.value, d.note
FROM <contract>._gloss.decision d JOIN <contract>._gloss.question q USING (question_id);
```

Where an answer corrects your assumption, change the stated fact, and
the view where it reads it. Every fact an answer settles, corrected or
confirmed, names that decision (`"decision": "<question id>"`).

## What you leave

An output its owner can sign, and a lake the next agent can carry on from without
you. Read it once as they will:

```sql read
SELECT object_name, column_name, property, value, decision, decided, measured, problem FROM gloss.facts('<contract>') WHERE part = '';
FROM gloss.contract('<contract>'); FROM gloss.open_questions('<contract>'); FROM gloss.checks('<contract>');
FROM gloss.unspecified('<contract>');
```

Then a short report: what was built, what the checks and filters find, what you
assumed, and what a person must decide.
