---
name: delivery
description: Load a later delivery of a source and tell the owners whether the source and the outputs that read it can still be relied on. Use when the user says that new files arrived for a source the lake already holds.
---
# Load a later delivery

After the load, find out whether each loaded source and each output that reads it can still be relied on: what the
delivery changed, what in it contradicts a contract, and what an owner has to decide. `gloss.downstream` lists the
views that read a table. Record each finding in the schema it concerns: in the source for its owner, in the output
for its consumer.

Before you ask an owner or report, have the delivery reviewed. Read the lake's skill `review`
(`skill://review/SKILL.md`). Start a second agent. Give it the text of that skill unchanged, the names of the loaded
sources and of the outputs that read them, the snapshot before the load, and nothing of what you found. The reviewer
records its findings in the lake, as the skill says. Take up each of its findings.

End with a report. For each output: what changed, whether its consumer can use the figures, and what its owner has
to decide. If the delivery contradicts no contract, say so.
