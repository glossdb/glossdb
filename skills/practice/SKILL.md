---
name: practice
description: The data engineering this lake expects, with statements that run - profiling a source, modelling facts and dimensions, bringing several systems together, checks by what they measure, deliveries, and what to verify before handing over. Use beside explore, agree, build and reload whenever you look at data, join it, sum it or check it.
---

# Practice

The other skills say what to do and for whom. This one is the craft itself. Read the
part you are about to need. Every statement runs as it stands once the names are
yours. What you find goes into the lake as the page says: a stated fact, a check, a
question.

## 1. Load as delivered

A source's table holds what was delivered, typed and named, and nothing else. Joins,
conversions and rules come later, in the contract's views, where they are stated and
can change without loading again.

- **Read a file as text first** and look at it, before any type is guessed:

```sql read
SELECT * FROM read_csv('<file>', all_varchar = true) LIMIT 20;
```

- **Type with `TRY_CAST`** in the build view and count what does not convert. A row
  whose number does not parse is kept with the number empty, and shows in a check.
  Say which texts stand for empty (`nullstr`), and which sign is the decimal point.
- **Keep every column and every row.** What the output does not need today, the next
  question does. Leaving something out is a decision of the contract, not of the load.
- **A wide file is made long.** Columns that are really values of one dimension (one
  column per month, per region) become rows with `UNPIVOT`: the dimension gets a
  column, and the next month needs no new column.
- **Rows of totals inside the data** (a line "Total", "All", `*`, or a parent beside
  its children) are not facts of the same grain. Keep them in the table, mark them,
  and leave them out of every sum. They are a control total to reconcile against.
- **Several rows for one key in one delivery** are a finding, or the source sends
  versions. Then say which row holds, by a column of the source, and keep only that:

```sql read
SELECT * FROM <source>.<table> QUALIFY row_number() OVER (PARTITION BY <key> ORDER BY <time> DESC) = 1;
```

## 2. Profile before you model

Three passes: each column, columns against each other, tables against each other.

**A table.** Rows, keys, rows without a key. Rows and keys are equal, or the key is
not the key (`gloss.key_candidate` proposes one, `gloss.key_repeats` lists repeats).

```sql read
SELECT count(*) AS rows, count(DISTINCT <key>) AS keys, count(*) - count(<key>) AS without_key FROM <source>.<table>;
```

**Every column at once.** How often empty, how many values, the range, the middle.

```sql read
SELECT column_name, column_type, null_percentage, approx_unique, min, max, q50 FROM (SUMMARIZE <source>.<table>);
```

**A column of few values** is a code. Read the values with their share, against the
code list a document gives. State them (`allowed_values`, `codes`).

```sql read
SELECT <column> AS value, count(*) AS rows, round(100.0 * count(*) / sum(count(*)) OVER (), 1) AS percent
FROM <source>.<table> GROUP BY 1 ORDER BY rows DESC LIMIT 30;
```

**Where a column is empty.** A column that is empty in 5 % of all rows may be empty
in every row of one member and in none of the others. Read the share by each
dimension of the table before you call it "sometimes empty":

```sql read
SELECT <dimension> AS member, count(*) AS rows, round(100.0 * (count(*) - count(<column>)) / count(*), 1) AS percent_empty
FROM <source>.<table> GROUP BY 1 ORDER BY percent_empty DESC;
```

**A column that carries nothing**: one value in every row, or empty throughout. Say so
and leave it out of the model. It may start to carry something with a later delivery.

**A text column that holds numbers or dates** (`gloss.text_shape` says which shapes).
Cast with `TRY_CAST` and count what does not convert: those rows are a finding, not
something to drop. An identifier stays text even when it looks like a number: leading
zeros and long numbers do not survive a cast.

```sql read
SELECT count(*) FILTER (WHERE <column> IS NOT NULL AND TRY_CAST(<column> AS DOUBLE) IS NULL) AS not_a_number FROM <source>.<table>;
```

**Does one column determine another?** A brand has one category, a site one region.
Where each value of the finer column has one value of the coarser, the two are levels
of one hierarchy: state it on the dimension (`hierarchy`). Where a few values have
two, those rows are a finding. Two columns that determine each other both ways (a
code and its name) are one dimension: one is the key, the other its label.

```sql read
SELECT count(*) AS values_with_more_than_one
FROM (SELECT <dimension> FROM <source>.<table> GROUP BY 1 HAVING count(DISTINCT <column>) > 1);
```

**Numbers of one row that depend on each other**: a quantity, a price and an amount;
a net, a tax and a gross; a start, an end and a duration. Write the dependency as an
expression and count the rows that disagree. It tells you which column is which, in
which unit, and whether tax or discount is inside.

```sql read
SELECT count(*) AS rows, count(*) FILTER (WHERE abs(<measure> - (<column>)) > 0.005) AS disagree FROM <source>.<table>;
```

**A unit beside the value.** Where a column next to a number says its unit or its
currency, the number is in several units. Read the values per unit, and convert
before any sum (`derivation`).

**Amounts that grew naturally** (invoices, populations, counts) start with a 1 about
three times in ten and with a 9 about once in twenty. First digits far from that, or
many round numbers, or one value repeated very often, point to defaults, limits or
made-up entries. It is a hint to look, not a finding.

**A key as text.** Blanks, upper and lower case and padding make one key look like
two. Measure it before a join; state what you normalise (`derivation`).

```sql read
SELECT count(DISTINCT <column>) AS as_delivered, count(DISTINCT upper(trim(<column>::VARCHAR))) AS trimmed_and_upper FROM <source>.<table>;
```

**A time column.** Its grain (a day, a month end, a second), its span, its gaps, and
what it means: when the event happened or when the row was recorded. The two differ
where a source corrects its past.

**Two tables.** `gloss.value_overlap` gives how many values of each side find a
partner and the most rows one value has on each side; `gloss.orphans` lists the
values without a partner. Read both before the first join.

- Values without a partner that are one population (cancelled orders, everything
  before a migration, one region) confirm the join and name a fact about the source.
  Misses scattered over everything argue against the join.
- Two columns of small integers overlap by coincidence. Names, values and meaning
  must agree, not only the overlap.
- A column that points to different tables depending on a type column is not one
  relationship. Say so in its description.
- A fact can arrive before the thing it refers to. Such an orphan heals with a later
  delivery: say since when it waits.
- Dates on both sides of a link have an order: an order line is not dated before its
  customer existed. Count the rows where it is the other way round.

```sql read
SELECT count(*) AS rows, count(*) FILTER (WHERE c.<time> < p.<from>) AS before_its_parent
FROM <source>.<table> c JOIN <source>.<other table> p ON c.<key> = p.<other key>;
```

## 3. Model

**The grain comes first.** Say what one row is before anything else, and keep one
grain per table. A header and its lines are two grains: a header's amount joined to
its lines repeats on every line.

**A fact is one of three kinds**, and the kind says how it behaves (`fact_type`):

| Kind | One row is | Measures | A delivery |
|---|---|---|---|
| `transaction` | an event: a sale, a payment, a movement | additive | adds rows; old rows do not change |
| `periodic snapshot` | a thing in a period: stock on a day, a balance at month end | levels, `semi-additive`: add across things in one period, never across periods | adds a period; a missing period is missing, not zero |
| `accumulating snapshot` | a process from start to end: an order through its steps, with several dates | additive, but rows are updated as the process moves on | changes old rows, and that is expected |

**A dimension** describes what facts refer to. Its key is unique. Join facts to it
with a `LEFT JOIN` and count the rows that found no partner: an inner join drops them
without a word.

**A dimension with history.** Either the source overwrites (the past is restated with
today's attributes: say so) or it keeps versions with the time each holds
(`validity`). Then a fact row means the version that held when it happened:

```sql read
SELECT f.<key>, d.<column> FROM <source>.<table> f
ASOF LEFT JOIN <source>.<other table> d ON f.<key> = d.<other key> AND f.<time> >= d.<from>;
```

**Joins that change sums.** Count the rows before and after every join. Two traps:

- *Fan*: the other side has several rows per key, so every measure of this side is
  repeated. Aggregate the other side to one row per key first.
- *Chasm*: two facts joined through what they share (both have a site, both an item).
  Each multiplies the other. Aggregate each to the shared grain, then join:

```sql read
WITH a AS (SELECT <dimension> AS member, sum(<measure>) AS total_a FROM <source>.<table> GROUP BY 1),
     b AS (SELECT <dimension> AS member, sum(<measure>) AS total_b FROM <source>.<other table> GROUP BY 1)
SELECT member, total_a, total_b FROM a FULL JOIN b USING (member);
```

**More than one way between two tables.** A sale has an order date and a ship date,
both pointing to the calendar; an order reaches a region through its customer and
through its store. Each way gives another figure. Say which one a figure means, in
the column's description, and never let a tool or a habit pick.

**A process across tables** (an order, its delivery, its invoice, its payment): each
step has its predecessor, and fewer things reach each later step. A payment without
an invoice, an invoice larger than its order, a step dated before the one it follows
are findings. How far each thing got is a figure the owner usually wants.

**How a measure adds up** (`additivity`):

- `additive`: sum over anything.
- `semi-additive`: within a period sum across members; across periods take the last
  value or the average, never the sum.

```sql read
SELECT <dimension> AS member, arg_max(<measure>, <time>) AS level_at_the_end FROM <source>.<table> GROUP BY 1;
```

- `ratio` (a rate, a price, a share, an average): sum the numerator and the
  denominator and divide. The average of ratios is another number.
- `non-additive` (a distinct count, a median): compute it again at each level.

A column of running totals (year to date, a meter reading) is a level, not a movement.
The movement of a period is the difference to the period before:

```sql read
SELECT <dimension> AS member, <time> AS at, <measure> - lag(<measure>) OVER (PARTITION BY <dimension> ORDER BY <time>) AS in_the_period
FROM <source>.<table>;
```

**The sign.** Returns, credit notes, reversals and corrections are negative in one
source, positive with a type code in the next. Find out which before you sum, and
state it. A share is 0 to 1 in one source and 0 to 100 in another.

Round at the end, once. A total of rounded parts drifts.

**Units, money and time.** One unit per column, stated (`unit`), on both ends: on the
source's column the unit as it was delivered, on the output's column the unit you
promise. Write a unit as its standard names it, so that two statements of the same
unit read the same: the SI symbol for a physical quantity (`kWh`, `MW`, `kg`, `m3`),
the ISO 4217 code for money (`USD`, `EUR`), `per` for a rate (`USD per MWh`), and a
plain word for a count (`orders`, `people`). Where the delivered value is turned into
the promised one, state how (`derivation`). A currency is converted with the
rate of the day the row happened, from a table of rates, not a number in a view. A
timestamp has a zone: state it, and say on which side of midnight a day ends. A
period that is not the calendar's (a fiscal year, a 4-4-5 month) comes from a
calendar table.

**An empty value says one of four things**: unknown, not applicable, zero, or not yet
(`empty_means`). Find out which before you sum or filter. Do not turn empty into 0:
an average changes with it. Texts such as `''`, `NA` or `-` are empty values in
disguise.

**A view gives the same rows for the same data.** No `now()`, no `current_date`, no
random sample in a view or a check: a check read at an earlier snapshot must give what
it gave then. "Fresh" is measured against the newest date in the data or the time of
the delivery, both of which the lake holds.

**Keys.** Use the key the source uses. A composite key is used whole: its first part
alone repeats rows. A number that names something in one system names something else
in the next: two systems share a key only where a document or a person says so.

## 4. Several sources of one thing

- **Keep each source as delivered**, in its own schema. Bring them together in the
  contract's views. The next delivery then compares like with like.
- **Conform** names, types, units and codes, each stated on the column it changes.
- **A mapping is data**: a table with the value as delivered, the value it becomes
  and where the pairing comes from. Not a `CASE` in a view. A value the mapping does
  not hold stays visible as unmapped, with its rows:

```sql read
SELECT s.<column> AS as_delivered, count(*) AS rows FROM <source>.<table> s
ANTI JOIN <source>.<other table> m ON s.<column> = m.<column> GROUP BY 1;
```

- **Name each code you map, with no `ELSE`.** A `CASE` with an `ELSE` gives a new code
  the meaning of an old one without a word. Without it, the new code comes out empty
  and a `required` filter shows it.
- **Stack** the conformed sources with `UNION ALL BY NAME`, with a column that says
  which source a row is from. That column is a dimension of every figure.
- **The same thing in two systems** is the same only by a shared key or a mapping
  someone gives you. Similar names and equal numbers are not evidence.
- **Account for every row.** Per source and period: the rows read, the rows served,
  and the rows left out with the reason for each (no mapping, a status that does not
  count, a duplicate). The three add up, or a join or a filter did something nobody
  stated.
- **The same name with two definitions** ("active", "net", "revenue") is the usual
  reason two systems do not match. Compare the definitions, not only the figures.
- **Read the sources side by side** before you believe they are conformed. A source
  whose typical value is a hundred times the others' is in another unit:

```sql read
SELECT <dimension> AS source, count(*) AS rows, median(<measure>) AS typical, min(<measure>) AS smallest, max(<measure>) AS largest
FROM <source>.<table> GROUP BY 1;
```

## 5. Checks, by what they measure

A check says which dimension of quality it measures (`"dimension"` beside `rule` and
`severity`), so that a contract's quality can be read dimension by dimension.

| Dimension | Asks | Usual means |
|---|---|---|
| `uniqueness` | is each thing there once | `key`; whole rows delivered twice |
| `completeness` | is everything there that should be | `required`; every expected period and member has rows |
| `conformity` | does a value have the agreed form | `pattern`, `allowed_values`, the type |
| `consistency` | do values agree with each other | `references`; dependent numbers; the output against its sources |
| `accuracy` | does it match the world | a control total, a figure the owner trusts, a second source; a plausible range (`minimum`, `maximum`) |
| `timeliness` | is it as fresh as agreed | the newest time against the delivery |
| `coverage` | which part of the whole does the data hold | the members present against a reference list |

A check is a view that returns the rows breaking its rule, with the columns needed
to find them again.

One check, one rule, one table or output. Twenty tables that must not hold a row twice
are twenty checks, named after their table, not one view that stacks the tables with
`UNION ALL`. Each then turns red alone, is counted alone under its dimension, and
points at the one table to repair. Only a rule that is about two tables, a
relationship or a reconciliation, reads two.

**Whole rows twice** (a key need not be stated for this):

```sql read
SELECT COLUMNS(*), count(*) AS times FROM <source>.<table> GROUP BY ALL HAVING count(*) > 1;
```

**Every expected period and member has rows.** A gap inside a member's periods is a
finding; so is a member that stops.

```sql read
WITH members AS (SELECT DISTINCT <dimension> AS member FROM <source>.<table>),
     periods AS (SELECT DISTINCT <period> AS period FROM <source>.<table>)
SELECT member, period FROM members CROSS JOIN periods
EXCEPT SELECT <dimension>, <period> FROM <source>.<table>;
```

**The output against its sources** (reconciliation). Per period and source, an
additive measure has the same total on both sides. Whatever the views between do to
the rows or the values shows here.

```sql read
SELECT period, s.total AS in_the_source, o.total AS in_the_output
FROM (SELECT <period> AS period, sum(<measure>) AS total FROM <source>.<table> GROUP BY 1) s
FULL JOIN (SELECT <period> AS period, sum(<measure>) AS total FROM <source>.<other table> GROUP BY 1) o USING (period)
WHERE s.total IS DISTINCT FROM o.total;
```

**Volume, fill rate and level over time**, each member against its own history: the
rows, how many are filled, the typical value. Monitoring tools call these volume,
null rate and distribution. A step in one member is a finding to explain.

```sql read
WITH by_period AS (
  SELECT <dimension> AS member, <period> AS period, count(*) AS rows, count(<measure>) AS filled, median(<measure>) AS typical
  FROM <source>.<table> GROUP BY ALL),
against AS (
  SELECT *, median(typical) OVER (PARTITION BY member) AS usual, median(rows) OVER (PARTITION BY member) AS usual_rows FROM by_period)
SELECT * FROM against
WHERE typical NOT BETWEEN usual / 3 AND usual * 3 OR filled < rows / 2 OR rows < usual_rows / 2;
```

**The distribution of a column's values over time** (distribution drift), for a
column with few values. Row counts do not show a change in what the values mean; the
shares do:

```sql read
SELECT period, code, rows, round(100.0 * rows / sum(rows) OVER (PARTITION BY period), 1) AS percent
FROM (SELECT <period> AS period, <column> AS code, count(*) AS rows FROM <source>.<table> GROUP BY ALL)
ORDER BY code, period;
```

A period nobody delivered is not among the data's own periods. Where the periods are
regular, hold them against a generated calendar (for months:
`range(first, last + INTERVAL 1 MONTH, INTERVAL 1 MONTH)`):

```sql read
WITH span AS (SELECT min(<period>) AS first, max(<period>) AS last FROM <source>.<table>)
SELECT unnest(range(first, last + 1)) AS period FROM span
EXCEPT SELECT <period> FROM <source>.<table>;
```

**How fresh:**

```sql read
SELECT max(<time>) AS newest FROM <source>.<table>;
```

**A tolerance is an assumption.** A factor of three or a half above is a start. Take
the tolerance from the member's own history and state it in the rule, so that the
owner can change it. Do not pick the number that makes today's data pass.

## 6. Deliveries

A source delivers `full`, `patch` or `append` (the page, "A source"). After each load:

- **Read the answer**: what came, went and changed per table, what is red.
- **The shape**: a new column is added by the server; a column that is gone shows in
  `gloss.broken_views('<contract>')`; a type that no longer fits stops the load. Each is a finding
  for the steward.
- **Impact, before you change something others read.** Changing a column, what it
  means or a fact assumed about it concerns everything built on it. Three questions,
  in this order:
  1. What reads the table at all? `gloss.downstream('<source>', '<table>')`: every view
     above it with its `distance`, outputs, checks and row views alike.
  2. What carries this column? `gloss.column_impact('<source>', '<table>', '<column>')`:
     the output columns made from it (`basis` `value`) and the views whose rows it
     decides (`basis` `rows`). An output that is in the first list and not in the
     second reads the table and not this column.
  3. Who has to know? The owner of each contract in the second list, with the output
     columns by name. The skill `audit` has the statements, and how to tell whether
     the lineage is whole.
- **What changed, by period.** New rows belong to the new period. Rows that changed
  in a period long closed mean the source restated its past: say which periods.

```sql read
SELECT <period> AS period, count(*) AS rows_new_or_changed
FROM (FROM <source>.<table> EXCEPT FROM <source>.<table> AT (VERSION => <snapshot_id>)) GROUP BY 1 ORDER BY 1;
```

- **Which member moved a total.** When a figure of the output changed more than its
  owner would expect, split the change by each dimension. One member that carries
  most of it is where to look:

```sql read
WITH this AS (SELECT <dimension> AS member, sum(<measure>) AS total FROM <source>.<table> GROUP BY 1),
     last AS (SELECT <dimension> AS member, sum(<measure>) AS total FROM <source>.<table> AT (VERSION => <snapshot_id>) GROUP BY 1)
SELECT member, last.total AS before, this.total AS after, coalesce(this.total, 0) - coalesce(last.total, 0) AS change
FROM this FULL JOIN last USING (member) ORDER BY abs(change) DESC;
```

- **Nothing changed** where a delivery was due: the same file came again. That is a
  finding about timeliness, and no check on values will show it.
- **The new period against the earlier ones**: the level read of section 5, and the
  shares of each code.
- **Loading the same delivery twice** changes nothing. Where it does, the key or the
  kind of delivery is stated wrongly.

## 7. Before you hand over

1. Each additive measure of the output reconciles with its sources, per period.
2. The row count is the same before and after every join that should not change it.
3. Two or three figures the owner will compute, computed by you, and one of them
   held against a figure they already trust.
4. One thing followed by hand from the file to the output: one order, one unit, one
   account. Every value on the way is explained by a stated fact.
5. The output read as its readers will: each measure by each dimension over time.
   What looks odd there, they will find next.
6. A long dimension is shown as its largest members and the rest together, and a
   count of people small enough to name someone is not shown at all
   (`classification`).
7. For each table and column: what one row is, the roles, the units, how each measure
   adds up, what an empty value means. Stated, with what each rests on.
