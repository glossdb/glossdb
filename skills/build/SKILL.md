---
name: build
description: Build an output table in the lake from sources, so that a person can sign it and other agents can answer from it - loads, views kept as tables, stated facts instead of numbers in queries, checks, questions for a person. Use when asked to build, model, harmonise or change a table.
---

# Build

The owner of an output signs it, and other agents answer from it. They
have the lake and nothing else: not you, not your notes. An auditor may
ask of any value which assumptions are in it, who stated each, why and
since when. What is in the lake as a stated fact, a check or a question
is there for them. A number or a rule inside a query, or in your
report, is not.

Read `doc://glossdb/reference.md` before the first write.

## The target comes first

Build to what was agreed: a data contract. It is a schema whose tables
are declared, with their columns and types, and whose terms are stated
facts (`SELECT * FROM gloss.term`). Where no contract is agreed for
what you were asked to build, agree one first: the skill `agree`. A
kept table outside a contract is an output nobody agreed, and
`gloss._checks.output_without_contract` says so.

Each table of the contract is filled by one view that returns its
columns with their types and names it under `table`. Everything has
its place (`doc://glossdb/reference.md`, "How the lake is laid out"):

- a source is a schema of its name; its loads are views in
  `<source>._build` and its tables lie in `<source>`, as delivered;
- the contract's steps are views in `<contract>._build`, and a step
  kept as a table for later steps lies there too;
- the contract's checks are views in `<contract>._checks`; a check on
  a delivery, such as a missing month or a new code, lives in
  `<source>._checks`;
- build the contract from the sources.

## The order of work

1. **Load what the target needs, and no more.** One load per file,
   with its `key` where the file has one, and with the texts that
   stand for no value (`nullstr = gloss.empty_texts()`). The load
   selects, names and types columns; joining and the rules of the
   business come after. Read `gloss.text_shape('<source>.<table>')`
   after the first load: a column of numbers or dates that stayed
   text is typed in the load, as the skill `quality` says.
2. **Shape in views of the contract's `_build`, over the sources'
   tables.** Keep every output, and
   every step worth looking at, as a table (`table` in the view's
   comment). Read the tables, not the views.
3. **Whatever shapes a value is a stated fact, and the query reads
   it.** A unit conversion, a code mapping, a tolerance, which rows are
   in and which are out: what the data does not show and its owner
   could decide otherwise. What a read of the data shows, such as the
   formats a date column comes in, is not repeated as a fact. Declare the property, state the
   fact on the column or table it belongs to, and read it in the view
   with `gloss.fact`. One property per kind of fact; look at
   `gloss.property` first.
4. **State what the lake checks, and write the checks it cannot.**
   A reference between tables is a row in `gloss.relationship`; a
   list of codes is `allowed_values`, a column that is never empty
   is `required`, a smallest or largest possible value is `minimum`
   or `maximum`, the form of a text is `pattern`, and the rows a
   table must have are its `row_count`, on the source's column as
   much as on the contract's. The lake checks these after every write. Write a check
   yourself for every other rule the target requires, in the
   contract's `_checks`, and for whatever a later load could break, in
   the `_checks` of the source it would arrive in: a key that must
   stay unique, a total that must agree between two tables, a month
   that must not be missing. The skill `quality` has the forms.
5. **Read each call's result.** It says what changed, which checks are
   not green and which measures moved. What a call states shows in the
   reads of `gloss` from the next call on: read `gloss.fact_now` or
   `gloss.check_state` in a call of its own, not in the one that
   states. A check that is not green is
   either a fault in the data, to be reported, or a rule that is wrong,
   to be asked about. Do not change a rule to make it green.
6. **State what you assume, and ask where the answer matters.** A
   fact you state without a person's word is an assumption, and the
   lake lists it with what depends on it (`gloss.assumption`). A
   person's time is short: a question they could not have answered
   differently teaches nothing and hides the ones that count. Before
   you put a fact to a person, ask three things of it, in this order:
   - **Can the data, or a document you hold, settle it?** Then settle
     it and state it, with the measurement or the passage as its
     reason. Do not ask.
   - **Does a result someone relies on change with the answer?** A
     column of an output, a term of the contract, a figure in a report.
     `output_columns` says how many columns of an output the fact flows
     into. Where nothing changes, state it and go on.
   - **Would a check show it if it were wrong?** What the lake watches
     turns red by itself: a required column, allowed values, a
     relationship, a key (`basis = 'measured'` in `gloss.fact_now`).
     State it and do not ask.

   What is left is a person's to decide: the data cannot settle it, a
   result changes with it, and no check would show the error. Put it
   as a question with the columns it concerns, what the data shows,
   and a form: the fields to settle, each with its choices and, as its
   `default`, what you assume. State the assumption you work with as a
   fact, call `ask`, and go on when they answered.

   This is how the work is shared, not a gap in yours. You propose and
   build; the people who own the data decide what only they know. Some
   of it is decided while you work, some later, when the owner has
   looked. Where nobody answers now, go on with the assumption you
   stated. The question waits in the lake with your proposal, the
   table is built on it, and a later answer changes the fact and
   through it the table. Name in your report what waits and what
   depends on it.

   A limit you chose (a tolerance, the largest change between two
   loads) is an assumption too: its reason says what it rests on, and
   a check that is red on it is reported with that. Rows that look
   wrong are a finding: ask about them as a question that names their
   table and says which rows.

## When a person has answered

```sql
SELECT q.id AS question_id, d.id AS decision_id, q.subjects, q.question, q.form, d.answer, d.value, d.note
FROM gloss.decision d JOIN gloss.question q ON q.id = d.question_id;
```

Where an answer corrects your assumption, change the stated fact, and
through it the table. Every fact an answer settles, corrected or
confirmed, names that decision (`decision` in the comment). Read what
the call moved: it is what the decision changed.

## Done

Go through this list before you close. Each line is a read, not a
feeling. The first four are reads the lake keeps in `gloss`; the
result of a call names them when they move.

- **Every column of the output is covered.**
  `SELECT * FROM gloss.column_without_check` lists the columns of an
  output that decide the rows of no check. For each: which check would
  turn red if its values went wrong at the next load? A column that is
  only copied still has a type, a range or a list of codes to hold. Add
  the checks that are missing.
- **Every assumption is stated, and those that matter are asked.**
  `SELECT * FROM gloss.assumption ORDER BY output_columns DESC, checks DESC`
  lists the facts you stated that no person decided and nothing
  watches, those the outputs depend on most first, and says whether a
  question is about each (`asked`). Go through the ones not asked with
  the three questions of step 6. The rest stay in the lake as
  assumptions: name the ones an output depends on in your report.
- **Nothing is loaded that nothing reads.**
  `SELECT * FROM gloss.load_not_read`. A list of file names or a text
  you loaded to read yourself may stay; say so in the report.
- **What waits for a person is in the report.**
  `SELECT * FROM gloss.question_open`.
- **Every rule of the target has its check**: the key; the required
  columns and the allowed values, stated; the references between
  tables, each a row in `gloss.relationship`.
- **No rule lives in a query alone.** Read your views once more: a
  number, a list of codes or a filter written into one is a stated
  fact that the view should read.
- **The last call's result is read**: the checks that are not green
  are either reported as faults in the data or asked about.

Then close with a short report: what was built, the properties you
declared and why, what the checks found, and what a person must decide.
