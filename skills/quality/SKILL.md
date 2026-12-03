---
name: quality
description: Find out what a table must hold and turn it into checks that run at every load - keys, relationships, codes, dates and amounts; what the lake checks by itself once it is stated, which functions it has, and how to write a function, a measure or a check of your own. Use while building, after a load that looks wrong, or when asked how far the data can be trusted.
---

# Quality

A check that nobody stated a rule for finds little. What carries from
one delivery to the next is a statement about the data that its owner
agreed, and the check that follows from it. So the work has three
steps, in this order:

1. **Find**: measure what the data holds.
2. **State**: write down what it must hold, as a fact. Put it to the
   owner where the data cannot settle it, a result someone relies on
   changes with it, and no check would show the error (the skill
   `build`, step 6).
3. **Check**: the rule runs after every write, and a call's result
   names it when it is not green.

A measurement alone proves nothing. A column that is 60 % empty may be
correct. Say what you measured, state what you assume, and ask.

## What each column is

Decide this first, column by column. It says which findings are worth
looking for.

| A column is | Look for | State |
|---|---|---|
| a key | every row filled, no value twice | `key` on the table |
| a reference to another table | values the other table does not hold | a row in `gloss.relationship` |
| a code | the list of values, new and missing ones | `allowed_values` on the column |
| a date | its formats, its range, gaps between periods | `minimum` and `maximum` where a date outside them cannot be right |
| an amount or a quantity | its unit, its sign, its smallest and largest value, its sum | `unit`; `minimum` and `maximum` where a value outside them cannot be right; `tolerance` where two figures must agree |
| a text with a form (an id, a code of fixed length) | the forms it takes (`gloss.text_shape`) | `pattern` |

A date is not a code. It groups and joins rows by time; do not list its
values as allowed values and do not compare its value sets.

## What the lake does once a thing is stated

No view of your own is needed for these. State the fact; the lake
measures and checks it after every write that changes the table.

| Stated | Check of the lake | Shows |
|---|---|---|
| `INSERT INTO gloss.relationship …` | `gloss._checks.relationship_orphans` | the rows whose columns are filled and find no row on the other side |
| `"required": true` on a column | `gloss._checks.required_empty` | the empty values |
| `"allowed_values": […]` on a column | `gloss._checks.value_not_allowed` | the values outside the list, with their rows |
| `"minimum": …`, `"maximum": …` on a column | `gloss._checks.value_out_of_range` | the values below or above, with their rows |
| `"pattern": "<regular expression>"` on a column | `gloss._checks.value_not_matching` | the values of another form, with their rows |
| `"row_count": {"minimum": …, "maximum": …}` on a table | `gloss._checks.row_count_outside` | the table's rows against the two |
| `"key": […]` on a load or a kept table | the call is refused | two rows with one key |

A source table's key is stated in the comment of its load, beside
`load` and `table`. Load first without it, read `gloss.key_candidate`,
then state it: a key that repeats refuses the load.

The lake's three checks return one row per relationship or column, so
their count is how many of those are broken; the rows behind each are
in the check's columns (`orphan_rows`, `empty_rows`, `rows_outside`).

A relationship that turned out wrong is withdrawn by a newer row for
the same columns that names no other table.

## Functions for finding

Each takes a table by its name in quotes and columns by their name.
Several columns go in brackets: `(a, b)`.

| Read | Gives |
|---|---|
| `SELECT * FROM gloss.key_candidate` | the single columns that are filled in every row and hold no value twice, from the measures the lake has; a small table has some by chance, and a key of several columns is not listed: try it with `key_repeats` |
| `SELECT * FROM gloss.key_repeats('<schema>.<table>', <column>)` | the keys that occur more than once |
| `SELECT * FROM gloss.value_overlap('<schema>.<table>', <column>, '<schema>.<table>', <column>)` | how many values each side has, how many they share, how many rows of the first lie outside, and a few values of each side alone |
| `SELECT * FROM gloss.orphans('<schema>.<table>', <column>, '<schema>.<table>', <column>)` | each key of the first table the second does not hold, and in how many rows it occurs |
| `SELECT * FROM gloss.text_shape('<schema>.<table>')` | per text column: how many values are on the list of empty texts, read as a number, as a number with a comma, or as a date by family of formats (a value may read in more than one), and as two different dates. Every other value is reduced to its shape, a digit to `9` and a run of letters to `A`: `other_commonest` holds up to five shapes with their count and an example, each covering at least a twentieth of those values, and `other_shapes` says how many shapes there are: free text has many and lists none. `commonest_value` is the column's most frequent value. The rows come in the table's column order |
| `SELECT * FROM gloss.measurement WHERE subject LIKE '<schema>.<table>%'` | per column the empty and distinct values, for numbers `sum`, `min` and `max`, each time the table changed |

**A relationship.** Take a column that looks like a reference and a
key candidate of the same type. `value_overlap` says whether nearly all
its rows find their key. State the relationship when the two tables
mean it, not when the numbers happen to fit: two columns of small
integers overlap by chance.

**Codes two sources share.** The same function, on a code column of
each source. Values on one side only are either a mapping that is
missing or a code that is new. State the mapping as a fact; ask which.

## A column that should be a number or a date

A database or a Parquet file brings its types. A CSV file does not, so
its load types it (`doc://glossdb/reference.md`, "Loading a file").
Load the file once with `all_varchar = true`, run `gloss.text_shape`
on the table, then change the load:

- `empty_texts` above zero in a key or a code column: a text of the
  lake's list (or `NA`) is a real value there. `NA` is a country and a
  common code. The reader's list holds for the whole file, so give the
  source a list without it:
  `CREATE MACRO <source>._build.empty_texts() AS list_filter(gloss.empty_texts(), lambda t: t <> '-');`
- Digits with a leading zero (`000100234`, `0010`) are not counted as
  numbers; they come back as a shape (`999999999`). Such a column is a
  key or a code: type it `VARCHAR`. Once the load no longer says
  `all_varchar`, the reader guesses every column `types` does not
  name, so name every key and code there.
- `numbers_with_comma`: a decimal comma (`decimal_separator = ','`) or
  a thousands separator. Look at a few values to tell which.

- **Read the shapes.** `text_shape` knows a number, a timestamp and a
  few common date formats. What it does not know it does not guess: it
  shows the shape. `99.99.99` in 4,000 values, `A9 9999` in 300: form
  your own reading and test it on the column with the engine's casts
  (`count(try_strptime(<column>, '<format>'))`, `count(TRY_CAST(… AS …))`).
  A column that is `other` throughout with one shape is a code or an
  id; with many shapes and none listed it is free text.
  `commonest_value` shows how a date or a number is written, its
  separators included.
- `numbers` is nearly `filled` and `other_commonest` shows shapes
  such as `A` with the example `TBD`: these texts stand for no value. Pass the reader the
  lake's list, `nullstr = gloss.empty_texts()`. Where a source has
  texts of its own, give it its list, one place for all its loads:
  `CREATE MACRO <source>._build.empty_texts() AS list_concat(gloss.empty_texts(), ['TBD', 'unknown']);`
- Then say what the column is: `types = {'<column>': 'DOUBLE'}` with
  `store_rejects = true`. A line that still does not fit is left out
  and counted, the call shows it, and `gloss._checks.load_rejected_rows`
  is red. Report such lines; do not widen the list of empty texts until
  it is green. Where a file always ends in a line that is no data (a
  note under the table), say so in your report and write a check of
  your own on the measure `rejected_rows` with the count you expect.
- A date split over a year and a month column: build the date in the
  load and state it `required`. Months such as 0, 88 or 99 then show
  as empty dates: they are codes for "unknown", to be asked about.
- Dates in more than one format: read them in the load with a function
  of the source, one format after the other.
  `CREATE MACRO <source>._build.read_day(x) AS coalesce(try_strptime(x, '%Y-%m-%d'), try_strptime(x, '%d/%m/%Y'), try_strptime(x, '%d-%b-%y'))::DATE;`
  Keep the delivered text beside the date while any value reads as
  none, and check it: `… WHERE <day> IS NULL AND <day>_text IS NOT NULL`.
- `dates_two_readings` above zero: these values are a valid date day
  first and another date month first. The column as a whole usually
  settles it. Where `dates_day_first` equals `filled` and
  `dates_month_first` is lower, some value has a day above 12 in the
  first place and the column is day first; the other way round it is
  month first. One such value per month is enough. Ask the owner, with
  the counts, only where the data leaves it open: both families read
  every value, or each reads values the other cannot, which means the
  column mixes formats. Before asking, try what else the delivery
  says: the month in the file's name, or another date of the same row.
  A format that changes from one file to the next is a finding: count
  the shapes per file or per month and report where it changes.

## A check of your own

Write one where the rule needs judgement the lake does not have. The
view returns the rows that break the rule; it may call a function.
Its comment states the rule and its severity:
`{"check": {"rule": "<the rule in words>", "severity": "major"}, "reason": "<why it matters>"}`.

- **Severity** is how much a broken row matters to those who read the
  data. `critical`: the figures are wrong and must not be used.
  `major`: a part of them is wrong or missing. `minor`: it is untidy
  and no figure changes. State `major` where you have no reason for
  another; where the contract gives a rule its severity, take that.
- **A check you write is tested by nobody.** The lake marks it
  `untested` (`gloss.check_state`, and a call's result). Green then
  says less than it seems: the view may not find what the rule says.
  Prefer what the lake checks by itself, which is tested with the
  server: a relationship, `required`, `allowed_values`, `minimum` and
  `maximum`, `pattern`, `row_count`, a key. Do not write a view for a
  rule one of these states. A limit you chose is still yours: the lake
  shows that a value lies outside it, not that the limit is right. For a
  check of your own, look at it once on rows you know break the rule,
  and say in your report which checks are untested.

- **A key that is not the kept key**:
  `CREATE VIEW <schema>._checks.<name> AS SELECT * FROM gloss.key_repeats('<schema>.<table>', (<a>, <b>));`
- **Two figures that must agree**: a header's total against the sum
  of its lines, a stock level against the movements since the last
  one, a count per day in one system against the same count in
  another. Join them and return the rows that differ by more than the
  column's `tolerance`, a stated fact the view reads
  (`gloss.fact('<schema>.<table>.<column>', 'tolerance')::DOUBLE`).
- **A reference the lake cannot state**: a column that points to one
  of two tables by a type beside it, or a row that must exist only in
  some state (a shipped order has a shipment). Write the join and
  return the rows without their other side.
- **A column against its own history**: a target on a measure,
  `… WHERE gloss.measured('<schema>.<table>.<column>', 'null_values') > <limit>`.
- **A delivery that stopped early**: a measure view that returns the
  newest date as a number, and a check that it moved since the load
  before (`gloss.drift`).

## Slices

A fault often sits in one store, one channel or one month and is
invisible in the total. Which columns slice a table is a statement,
not a default: pick them with the owner. Period and source are nearly
always two of them.

- Write a measure with `part`: `SELECT <dimension> AS part, <rate> AS value … GROUP BY 1`.
  Each part then has its own history and its own drift.
- Compare rates and ratios between slices: a share of empty values, an
  average price. Compare volumes only with the same slice's own past: a
  large store sells more than a small one, and that is no finding.

## A function of your own

When you write the same read a third time, make it a function in the
`_build` of the schema it serves: `CREATE MACRO <schema>._build.<name>(t, k) AS TABLE SELECT … FROM query_table(t) …`.
`query_table` reads the table a text names; a column is passed by its
name. The functions of `gloss` are written this way and can be read:
`SELECT macro_definition FROM duckdb_functions() WHERE schema_name = 'gloss'`.
A function finds; it becomes a rule only when a check calls it.

## What to say at the end

Per table: what is stated and checked, what you measured and stated as
an assumption, and what you could not tell. A table with no stated
relationship, no code list and no check on its amounts is not known to
be good. Say so.
