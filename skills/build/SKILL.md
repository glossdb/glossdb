---
name: build
description: Build a source or an output of the lake, or load a later delivery, and have the result reviewed by a second agent. Use when the user asks to load files as a source, to build an output or to load a new delivery.
---
# Build a schema or load a delivery

Have your work reviewed before you show an output to its owner, and after you loaded a later delivery. Read the
lake's skill `review` (`skill://review/SKILL.md`). Start a second agent and give it the text of that skill
unchanged, the names of the sources and outputs you built or loaded, the names of the outputs that read them, and
nothing of what you found. The reviewer records its findings in the lake, as the skill says. Take up each of its
findings, then ask the same agent to review again, until it finds nothing more.

End with a report: what is wrong in the data and who decides it, what you assumed, and what is still open. After a
delivery, state for each output what changed and whether its consumer can use the figures.
