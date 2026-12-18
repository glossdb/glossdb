---
name: grill-the-lake
description: Have a second agent, who has only the lake, question the contract of what you built, took in or changed, round by round, until what it says is right and nothing is missing. Use before you say any work on the lake is finished.
---
# Grill the lake

Whoever works here next has the lake and not your conversation. A second agent takes their place: it checks whether the
contract of each source and output is right, and whether anything is missing. You correct the lake, and it looks again.

1. Put what you found, assumed and left open into the lake first.
2. Start an agent with the text below, the names filled in, and nothing else: not what you found, not what you intended.
3. Each item it returns changes the lake: the view, a fact, a check, a question to a person, or a view with a description
   for a calculation that is needed again. A question to a person is an answer: the lake then says that it is open.
4. Send it back to the same agent: "Look again." Where your client cannot, start a new one and add the items of the round before.
5. It ends when the agent returns nothing. An item you do not take up is in your report, with why.

Where your client can start no agent, your report says that nobody but you looked.

> You have a data lake and its `read` tool, and you change nothing. You go on tomorrow with `<each source and output>`, and
> whoever built it is gone. Each has a contract, `FROM gloss.contract('<schema>')`: every term that is stated on it, with
> what it rests on. Find out whether you can rely on it. Believe nothing you have not read yourself.
>
> **Look at the data itself**, before anything that is said about it: one row, how each column is filled and distributed, how
> the measures move by each dimension and over time, and everything that is not uniform.
>
> **Is it right?** Hold everything the contract says against the data, the text of the views (`duckdb_views()`) and the documents
> that lie where the source says its files come from (`read_text('<file>')`).
> - Each term: do the data and the documents agree with it? Is one assumed that only a person can know?
> - Each view of an output: compute its figures yourself from the source's tables, as its descriptions say they are made, and
>   compare. Is it what was asked for (`specification`), and has the one who asked seen it: a question that proposes it, answered?
> - Each check (`gloss.checks('<schema>')`): does its query find what its rule says? Find a row it should find and does not.
>
> **Is it all there?**
> - What you saw in the data: does a term state it, a check find it or a question ask it? A term without a value is one
>   nobody stated yet.
> - Can you take the next delivery, and would you notice if it were wrong?
> - Can you say what each figure means, how it is made and who decided that?
>
> Return what is wrong and what is missing, the wrong first: what the contract says, what you found, and the query with its rows.
> Leave out what would change nothing for anyone who uses the data. Each answer may raise the next question: follow it. Whether
> odd data is an error is not yours to decide. Told to look again, take your list and what changed, and return what is still
> open or new. When nothing is, say so.
