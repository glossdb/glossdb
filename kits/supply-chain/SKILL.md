---
name: supply-chain
description: Supply chain and operations for a small or mid-sized company - items, sites, stock, orders, deliveries and plans, the figures planners and controllers read, the rules that always hold, and the definitions to settle with them. Use beside explore, agree and build when the sources are ERP, warehouse or planning data, or to hold an existing contract against what supply chain expects.
---

# Supply chain

For data whose readers plan and control the flow of goods: purchasing, stock,
production, delivery. It adds the business to the skills `explore`,
`agree` and `build`: what the
tables usually are, what must hold, and which words mean two things. The company's
own definitions are the owner's.

## What the tables usually are

| Table | Kind | One row is | Mind |
|---|---|---|---|
| stock on hand | periodic snapshot | an item at a site (and lot, and status) on a day | a level: add across sites on one day, never across days |
| stock movements | transaction fact | a receipt, an issue, a transfer, a correction | the sign or a movement type says the direction; a transfer is two lines |
| purchase orders, sales orders, production orders | accumulating snapshot | an order line from entry to completion | several dates and quantities: ordered, confirmed, delivered, invoiced |
| deliveries, shipments | transaction fact | a line shipped or received | one order line can ship in parts: a bridge to the order |
| demand plan, forecast, supply plan | periodic snapshot | an item and site in a week or month, per version | another grain and another calendar than the actuals |
| items | dimension with a hierarchy | an item | item, group, brand or family; the base unit and the other units with their factors |
| bill of materials | bridge | a component in a parent, with a quantity | joining through it multiplies rows: that is its purpose |
| sites, warehouses, suppliers, customers | dimensions | | a site opens, closes, or moves to another system |

## What always holds

Each is a check where the data can carry it (`"dimension": "consistency"` unless said):

- Opening stock plus receipts minus issues, with corrections, equals closing stock,
  per item and site.
- What leaves one site in a transfer arrives at the other, or is in transit.
- Delivered is at most ordered, and invoiced at most delivered, per order line,
  unless over-delivery is agreed.
- A step is not dated before the one it follows: order, confirmation, shipment,
  receipt.
- Stock is not negative (accuracy). Where a system allows it, that is a fact to state.
- An item's units convert with one factor per pair of units, the same in every table.
- Every stock line, order line and plan line has an item and a site that exist.
- A snapshot is of the day it says: the newest stock date against the delivery
  (timeliness), and every site is in it (completeness).

```sql read
SELECT <dimension> AS site, max(<time>) AS newest_stock_date, count(*) AS rows FROM <source>.<table> GROUP BY 1;
```

## Words that mean two things: settle each with the owner

- **Stock**: on hand, or available (less reserved, blocked, in quality inspection);
  with or without stock in transit, on consignment or at a subcontractor.
- **Demand**: orders received, shipments made, or the forecast; with or without
  cancelled and returned lines.
- **On time, in full**: against the date the customer asked for or the date confirmed;
  per order or per line; with which tolerance in days and in quantity.
- **Lead time**: from the order or from its confirmation; to shipment or to receipt;
  in calendar days or working days.
- **Stock cover** (days of supply): against past consumption or the forecast, over
  which horizon.
- **Forecast accuracy**: which error (the weighted absolute percentage error is the
  usual one), at which level (item, family, site), and with which lead of the forecast.
- **The value of stock**: at standard cost, moving average or first in, first out.
- **The planning week**: ISO weeks, the company's own calendar, or months.

## How the figures add up

- Movements and order quantities are additive. Stock is semi-additive: the last
  level of the period, or its average.
- Quantities add up only in one unit. Convert to the base unit, by item, before any
  sum. Value adds up where quantity does not, across items.
- Service level, fill rate, forecast accuracy, turnover and stock cover are ratios:
  divide the summed parts again at every level. An average of the items' percentages
  is another figure.
- Plan and actual are two facts at two grains and two calendars. Aggregate each to
  where they meet, then compare.

## What to take care of

- **Item numbers** are text. One item has a number per system and a group number
  above them: they are joined by the company's mapping, as data, never by look.
- **A unit beside the quantity** (piece, case, pallet, kilogram) means the column
  holds several units. Read the quantities per unit before you sum.
- **Lots and shelf life**: stock that expires is not available to the same demand.
- **A deleted or blocked item** stays in the tables: say whether the figures count it.
- **Exploding a bill of materials** multiplies quantities level by level. Check the
  result against a parent you can calculate by hand.
- **A late or repeated extract** looks like a day without movement.

## Holding a contract against this

For a contract that exists: read its terms and checks, and go through the three lists
above. A rule the data can carry and no check measures is a check to propose. A word
of the second list that the contract uses and does not define is a question to its
owner, with the readings and what each does to a figure. A quantity without its unit
or a stock figure without its additivity is a fact to state. Change nothing the
owner decided.

```sql read
SELECT object_name, column_name, property, value, decided, measured FROM gloss.facts('<contract>') WHERE part = '';
SELECT object_name, rule, severity, dimension FROM gloss.checks('<contract>');
```
