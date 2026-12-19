---
name: build
description: Build a source or an output of the lake and have it reviewed by a second agent before its owner sees it. Use when the user asks to load files as a new source or to build an output.
---
# Build a source or an output

Have your work reviewed before you show an output to its owner. Read the lake's skill `review`
(`skill://review/SKILL.md`). Start a second agent and give it the text of that skill unchanged, the names of the
sources and outputs you built, and nothing of what you found. The reviewer records its findings in the lake, as the
skill says. Take up each of its findings, then ask the same agent to review again, until it finds nothing more.

End with a report: what is wrong in the data and who decides it, what you assumed, and what is still open.
