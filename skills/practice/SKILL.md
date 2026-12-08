---
name: practice
description: The data engineering this lake expects, with statements that run - profiling a source, modelling facts and dimensions, bringing several systems together, checks by what they measure, deliveries, and what to verify before handing over. Use beside explore, agree, build and reload whenever you look at data, join it, sum it or check it.
---

# Practice

The other skills say what to do and for whom. This one is the craft itself. Read the
part you are about to need. Every statement runs as it stands once the names are
yours. What you find goes into the lake as the page says: a stated fact, a check, a
question.

## 1. Profile before you model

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
two, those rows are a finding.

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

**Two tables.** `gloss.value_overlap` gives how many values of each side find a
partner and the most rows one value has on each side; `gloss.orphans` lists the
values without a partner. Read both before the first join.

## 2. Model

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

Round at the end, once. A total of rounded parts drifts.

**Units, money and time.** One unit per column, stated (`unit`). Where the delivered
value is turned into it, state how (`derivation`). A currency is converted with the
rate of the day the row happened, from a table of rates, not a number in a view. A
timestamp has a zone: state it, and say on which side of midnight a day ends. A
period that is not the calendar's (a fiscal year, a 4-4-5 month) comes from a
calendar table.

**An empty value says one of four things**: unknown, not applicable, zero, or not yet
(`empty_means`). Find out which before you sum or filter. Do not turn empty into 0:
an average changes with it. Texts such as `''`, `NA` or `-` are empty values in
disguise.

**Keys.** Use the key the source uses. A composite key is used whole: its first part
alone repeats rows. A number that names something in one system names something else
in the next: two systems share a key only where a document or a person says so.

## 3. Several sources of one thing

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

- **Stack** the conformed sources with `UNION ALL BY NAME`, with a column that says
  which source a row is from. That column is a dimension of every figure.
- **The same thing in two systems** is the same only by a shared key or a mapping
  someone gives you. Similar names and equal numbers are not evidence.
- **Read the sources side by side** before you believe they are conformed. A source
  whose typical value is a hundred times the others' is in another unit:

```sql read
SELECT <dimension> AS source, count(*) AS rows, median(<measure>) AS typical, min(<measure>) AS smallest, max(<measure>) AS largest
FROM <source>.<table> GROUP BY 1;
```

## 4. Checks, by what they measure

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
additive measure has the same total on both sides. A join that multiplies or loses
rows, a filter that cuts too much, a conversion applied twice: all show here.

```sql read
SELECT period, s.total AS in_the_source, o.total AS in_the_output
FROM (SELECT <period> AS period, sum(<measure>) AS total FROM <source>.<table> GROUP BY 1) s
FULL JOIN (SELECT <period> AS period, sum(<measure>) AS total FROM <source>.<other table> GROUP BY 1) o USING (period)
WHERE s.total IS DISTINCT FROM o.total;
```

**The level of a measure over time**, each member against its own history: the
typical value, the rows, how many are filled. A unit that changes, a column that goes
empty and a volume that halves each show as a step in one member.

```sql read
WITH by_period AS (
  SELECT <dimension> AS member, <period> AS period, count(*) AS rows, count(<measure>) AS filled, median(<measure>) AS typical
  FROM <source>.<table> GROUP BY ALL),
against AS (
  SELECT *, median(typical) OVER (PARTITION BY member) AS usual, median(rows) OVER (PARTITION BY member) AS usual_rows FROM by_period)
SELECT * FROM against
WHERE typical NOT BETWEEN usual / 3 AND usual * 3 OR filled < rows / 2 OR rows < usual_rows / 2;
```

**The share of each code over time.** A code that is remapped keeps the row count and
moves the shares:

```sql read
SELECT period, code, rows, round(100.0 * rows / sum(rows) OVER (PARTITION BY period), 1) AS percent
FROM (SELECT <period> AS period, <column> AS code, count(*) AS rows FROM <source>.<table> GROUP BY ALL)
ORDER BY code, period;
```

**How fresh:**

```sql read
SELECT max(<time>) AS newest FROM <source>.<table>;
```

**A tolerance is an assumption.** A factor of three or a half above is a start. Take
the tolerance from the member's own history and state it in the rule, so that the
owner can change it. Do not pick the number that makes today's data pass.

## 5. Deliveries

A source delivers `full`, `patch` or `append` (the page, "A source"). After each load:

- **Read the answer**: what came, went and changed per table, what is red.
- **The shape**: a new column is added by the server; a column that is gone shows in
  `gloss.column_gone`; a type that no longer fits stops the load. Each is a finding
  for the steward.
- **What changed, by period.** New rows belong to the new period. Rows that changed
  in a period long closed mean the source restated its past: say which periods.

```sql read
SELECT <period> AS period, count(*) AS rows_new_or_changed
FROM (FROM <source>.<table> EXCEPT FROM <source>.<table> AT (VERSION => <snapshot_id>)) GROUP BY 1 ORDER BY 1;
```

- **Nothing changed** where a delivery was due: the same file came again. That is a
  finding about timeliness, and no check on values will show it.
- **The new period against the earlier ones**: the level read of section 4, and the
  shares of each code.
- **Loading the same delivery twice** changes nothing. Where it does, the key or the
  kind of delivery is stated wrongly.

## 6. Before you hand over

1. Each additive measure of the output reconciles with its sources, per period.
2. The row count is the same before and after every join that should not change it.
3. Two or three figures the owner will compute, computed by you, and one of them
   held against a figure they already trust.
4. The output read as its readers will: each measure by each dimension over time.
   What looks odd there, they will find next.
5. For each table and column: what one row is, the roles, the units, how each measure
   adds up, what an empty value means. Stated, with what each rests on.
