---
name: agree
description: Agree a data contract with the owner of an output before it is built - the outputs, each column's
  name, type and meaning, the rules it holds, who owns it. Use when someone asks for a table, a report or a dataset.
---
# Agree

Agreeing here is requirements work done on the real data: the proposal is the output itself, as a view, and the
owner agrees by looking at it and answering in a card. You bring what the sources can give; they say what they
need and what its words mean. A contract here is a data contract as the trade knows it (it reads out as ODCS),
and it is `active` in the lake where its owner, a person, stated so.

You work for the owner of the output. Their time is what this costs.

## The form

| # | In the trade | Here | You read back |
|---|---|---|---|
| 1 | Know what can be had before you promise it | the sources as `explore` left them: `gloss.facts('<source>')`, `gloss.open_questions('<source>')` | an open question on a source is a term you cannot promise yet |
| 2 | Prototype the deliverable | a schema `<contract>` with `purpose` and `owner`; each output a view in it, with `grain` and `key`, and `description`, `role`, `unit`, `additivity` on its columns | `gloss.unspecified('<contract>')` empty; `gloss.contract('<contract>')`: `draft` |
| 3 | Test the definition on figures | two or three figures the owner will read from it, computed by you from the view | where you had to choose between two columns or two readings, that choice is a question |
| 4 | Walk the owner through the deliverable | a question with `proposal` `'<contract>.<output>'`, one per output; `subjects` lists the output and each column | in the card they keep, rename or drop columns and say what is missing |
| 5 | Settle each definition, and what happens to a row that breaks a rule | one question per term with a `form`, your reading as its `default`, the counts as `evidence`; for a rule: mark the row or leave it out | `<contract>._gloss.decision`; then `"decision": "<question id>"` on the fact, `leave_out` where they said so, the view changed where they changed it |
| 6 | Sign-off | the owner's: `status` `active` on the contract, stated by a person. `ask` with the contract as `schema` puts the open questions and the contract as it stands before them. A status you state does not count | `gloss.contract('<contract>')`: `active`, `accepted_by`; later `changed_since` counts what was stated after |

## What the answer tells you

- A decision reaches what its question asked and no further. The owner looking at an output settles its columns
  and their names; what you stated on those columns stays assumed until a question about it is answered. So ask
  for each term a figure depends on, and for no other.
- `terms_assumed` in `gloss.contract` above zero on an accepted contract is not a fault: it says how much of it is
  your reading. Name those terms in your report.
- `changed_since` above zero: the contract was changed after its owner accepted it. Put it before them again.
- A delivery never changes the status. A contract stays accepted while its checks go red: that is its use.

## Yours, and the owner's

Yours: the proposal, on the data, with every term stated and what it rests on; what the sources cannot give, said
before it is promised.

The owner's: what a term means, which rows count, what happens to a row that breaks a rule, how bad a broken rule
is (`severity`), whether a known error is accepted, and the acceptance itself.

Ask by proposing. The owner answers what is put before them and does not volunteer the rest: a column the
question does not show is one they did not see. Where several outputs share columns, put one before them first
and carry the answer to the others. After a correction, change what they asked for and nothing else.

Where the owner is not there, the contract stays `draft` with your terms stated and the questions waiting. That is
a normal state: build on it and say so.

## A second agent, where your client can start one

Before you put a definition to the owner, let an agent that has not seen your reasoning try it:

> Here is an output, `<contract>.<output>`, and what its columns are said to mean (`gloss.facts('<contract>')`).
> Through the lake's `read` tool only, compute <the figure> from it, and separately from the sources it reads.
> Say what you got each way and every choice you had to make to get there. Do not explain a difference.

A choice it had to make is a term the contract leaves open. A difference is yours to interpret.

## What you leave

```sql read
FROM gloss.contract('<contract>'); FROM gloss.open_questions('<contract>');
SELECT object_name, column_name, property, value, decided, measured FROM gloss.facts('<contract>') WHERE part = '';
SELECT document FROM gloss.odcs('<contract>');
```

The contract in five lines, what is decided, what is your reading, what waits for the owner. Then `build`, in the
same piece of work where an output was asked for.
