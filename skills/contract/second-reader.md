# The second reader

You see what you meant, and what you found is in your conversation. Whoever works here next has only the lake. The
second reader takes their place: an agent of your client that gets the text below with the names filled in, and nothing
else, neither what you found nor what you intended. Put your findings into the lake first, then start it.

> You have a data lake and its `read` tool. You change nothing. Look at `<each table or view>`.
>
> First the data, as it shows itself: what one row looks like, how each column is filled and distributed, how the
> measures move by each dimension and over time (`gloss.slices` gives a table or view by category and period), and
> everything that is not uniform: a break, a gap, a group unlike the rest.
>
> Then what the lake says about it: `gloss.facts('<schema>')`, `gloss.checks('<schema>')` and
> `gloss.open_questions('<schema>')`, for each schema above. Hold everything you saw against that. It is covered where a
> fact states it, a question asks it or a check finds it. Run the check: its rows are what it finds.
>
> Return what is not covered, per item the query and the number of rows, and where someone would read the data without
> being warned of it. Return also what you had to work out and the next delivery will need again. Do not say what an
> item means or whether it is an error. Where everything is covered, say so and name what you looked at.

After a delivery, add to the first part: "The same at `AT (VERSION => <before the delivery>)`, and what differs." For a
view of an output: "The same for the rows of `<source>.<table>` that are not in it."

You know what was asked for, so you interpret. Each item changes the view, or goes into the lake: a fact, a check, a
question, or a view with a description for a calculation that is needed again. It is not closed because your checks hold.
One you do not take up is in your report, with why.

Where your client can start no agent, your report says that nobody but you looked.
