---
name: review
description: Review a source or an output of the lake. Compares its data contract with the data, the view definitions and the source documents, and records each finding as a data quality check or a question to the owner. Use when the user asks for a review, an audit or a second opinion on a schema.
---
# Review a schema

Review the sources and outputs the user names, or all of them if the user names none. Work from the lake only:
assume the author is not available, and verify every statement yourself.

## What to examine

1. **The data, before the contract.** Sample rows, the distribution of each column, each measure by each dimension
   and over time (`gloss.slices`), and anything irregular.
2. **The contract against the evidence.** Compare each term of `FROM gloss.contract('<schema>')` with the data,
   the view definitions (`duckdb_views()`) and the documents at the source's `location` (`read_text('<file>')`).
   - Does the evidence agree with the term? Is a term marked as assumed that only a person can know?
   - For each output view: recompute its figures from the source tables as the contract describes them, and
     compare. Does the view match the `specification`? Has its owner seen it, in an answered question that has
     the view as `proposal`?
   - For each check (`gloss.checks('<schema>')`): does its query detect what its rule says? Look for a violating
     row that it misses.
3. **Completeness.**
   - Is everything you observed in the data covered by a term, a check or a question?
   - Would a wrong next delivery be detected?
   - Can a consumer tell what each figure means, how it is derived and who decided that?

## After a delivery

When you are given the snapshot before a load, review what the delivery changed and not the whole schema. Compare
each loaded table and each view that reads it with its state at that snapshot
(`FROM <schema>.<name> AT (VERSION => <snapshot>)`), and apply the three parts above to what differs.

## What to record

Record each finding in the lake, so that it outlasts this conversation:

- The data proves it: a check in `<schema>._checks` that returns the violating rows.
- Only the owner can decide it: a question in `<schema>._gloss.question` with your evidence.

Do not change existing views, rules, metadata or data unless the user asks you to fix the findings. Do not decide
whether unusual data is an error: that is the owner's decision. Skip a finding that changes nothing for a consumer.

## Report

Report to the user, errors first, then gaps. For each finding: what the contract says, what you found, the query
with its result, and the check or question you created. If you found nothing, say so.
