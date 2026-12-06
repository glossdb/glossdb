---
name: quality
description: Find out what a table must hold and turn it into filters and checks that are read at every load - keys, references, codes, dates and amounts; how to type a column of a text file. Use when loading a source, building an output, or asked whether data can be trusted.
---

# Quality

A check that nobody stated a rule for finds little. What carries from
one delivery to the next is a statement about the data that its owner
agreed, and the filter or check that follows from it. So the work has
three steps, in this order:

1. **Find**: measure what the data holds, in `read` calls.
2. **State**: write down what it must hold, as a fact. Put it to the
   owner where the data cannot settle it, a result someone relies on
   changes with it, and nothing would show the error (the skill
   `build`, step 6).
3. **Check**: a filter or a check view. The answer to a call names it
   when the call touched its table.

A measurement alone proves nothing. A column that is 60 % empty may be
correct. Say what you measured, state what you assume, and ask.

## What each column is

Decide this first, column by column. It says which findings are worth
looking for.

| A column is | Look for | State |
|---|---|---|
| a key | every row filled, no value twice (`gloss.key_candidate`, `gloss.key_repeats`) | `key` on the build view or the output |
| a reference to another table | how far the two columns hold the same values (`gloss.value_overlap`), the values the other table does not hold (`gloss.orphans`) | `references` on the column |
| a code | the list of values, new and missing ones | `allowed_values` on the column |
| a date | its formats, its range, gaps between periods | `minimum` and `maximum` where a date outside them cannot be right |
| an amount or a quantity | its unit, its sign, its smallest and largest value | `unit`; `minimum` and `maximum` where a value outside them cannot be right |
| a text with a form (an id, a code of fixed length) | the forms it takes (`gloss.text_shape`) | `pattern` |

A date is not a code. It groups and joins rows by time; do not list its
values as allowed values.

## Filters

A filter is stated on a column and holds per row: `required`,
`allowed_values`, `minimum`, `maximum`, `pattern`, `references`.
`minimum` and `maximum` take a value or another column of the row.
`references` is a relationship: the value is a value of another
table's column, `{"table": "<schema>.<table>", "column": "<column>"}`. No view of your
own is needed. The table's row view gives every row with the filters it
breaks, and the answer to a call that touched the table counts them.

```sql
COMMENT ON COLUMN <source>.<table>.<column> IS '{"description": "<what it means>", "required": true, "minimum": 0}';
```

```sql read
SELECT unnest(breaks) AS filter, count(*) AS rows FROM <source>._checks.<table>_checked GROUP BY 1;
FROM <source>._checks.<table>_checked WHERE len(breaks) > 0 LIMIT 20;
```

A limit you chose is still yours: the row view shows that a value lies
outside it, not that the limit is right.

## A check of your own

Write one for a rule a filter cannot say: it spans rows or tables. The
view returns the rows that break the rule. Its comment states the rule
and its severity. Run the query in a `read` call first, once on rows
you know break the rule.

- **Severity** is how much a broken row matters to those who read the
  data. `critical`: the figures are wrong and must not be used.
  `major`: a part of them is wrong or missing. `minor`: it is untidy
  and no figure changes. State `major` where you have no reason for
  another; where the contract gives a rule its severity, take that.

A key that must stay unique, and a reference that must find its row:

```sql
CREATE VIEW <source>._checks.<check>_twice AS
  SELECT <key>, count(*) AS n FROM <source>.<table> GROUP BY ALL HAVING count(*) > 1;
COMMENT ON VIEW <source>._checks.<check>_twice IS '{"check": {"rule": "<the key identifies a row>", "severity": "critical"}}';
CREATE VIEW <contract>._checks.<check>_lost AS
  SELECT o.<key> FROM <contract>.<output> o ANTI JOIN <source>.<table> t ON t.<key> = o.<key>;
COMMENT ON VIEW <contract>._checks.<check>_lost IS '{"check": {"rule": "<every row of the output has its source row>", "severity": "major"}}';
```

Other forms:

- **Two figures that must agree**: a header's total against the sum of
  its lines, a count per day in one system against the same count in
  another. Join them and return the rows that differ by more than the
  owner accepts; state that tolerance on the column.
- **A reference that depends on a state**: a row that must exist only
  in some state. Write the join and return the rows without their
  other side.
- **A delivery against the one before**: compare the table with itself
  as of the snapshot before the load,
  `FROM <table> AT (VERSION => <snapshot_id>)`: rows that vanished, a
  newest date that did not move.

## A column that should be a number or a date

A database or a Parquet file brings its types. A CSV file does not, so
its build view types it. Look at the file once as text, in a `read`
call:

```sql read
SELECT count(<column>) AS filled, count(TRY_CAST(<column> AS DOUBLE)) AS numbers,
       count(TRY_CAST(<column> AS DATE)) AS iso_dates, count(try_strptime(<column>, '%d/%m/%Y')) AS day_first
FROM read_csv('<file>', all_varchar = true);
```

- Digits with a leading zero (`000100234`, `0010`) are a key or a code:
  type the column `VARCHAR` (`types = {'<column>': 'VARCHAR'}`).
- Texts that stand for no value (`TBD`, `-`, `n/a`): pass them to the
  reader, `nullstr = ['TBD', '-']`. In a key or a code column such a
  text may be a real value: `NA` is a country.
- A decimal comma: `decimal_separator = ','`. Look at a few values to
  tell it from a thousands separator.
- Dates in more than one format: read them in the build view, one
  format after the other, and keep the delivered text beside the date
  while any value reads as none:
  `coalesce(try_strptime(x, '%Y-%m-%d'), try_strptime(x, '%d/%m/%Y'))::DATE`.
- A value that is a valid date day first and another date month first:
  the column as a whole usually settles it. One value with a day above
  12 is enough. Ask the owner, with the counts, only where the data
  leaves it open.
- A date split over a year and a month column: build the date in the
  build view and state it `required`. Months such as 0 or 99 then show
  as empty dates: they are codes for "unknown", to be asked about.

A value that does not convert stops the load; the table stays as it
was and the engine's message is in `failed_after_call`.

## Slices

A fault often sits in one store, one channel or one month and is
invisible in the total. Which columns slice a table is a statement, not
a default: pick them with the owner. Compare rates between slices (a
share of empty values, an average); compare volumes only with the same
slice's own past.

## What to say at the end

Per table: what is stated and checked, what you measured and stated as
an assumption, and what you could not tell. A table with no key, no
code list and no check on its amounts is not known to be good. Say so.
