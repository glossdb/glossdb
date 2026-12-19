---
name: supply-chain
description: Supply chain and operations for a small or mid-sized company - items, sites, stock, orders, deliveries and plans, the figures planners and controllers read, the rules that always hold, and the definitions to agree with them. Use when the sources are ERP, warehouse or planning data, or to review an existing contract against what supply chain expects.
---

# Supply chain

Domain knowledge for data used to plan and control the flow of goods: purchasing, stock,
production, delivery. It lists the typical tables, the rules that always hold, and the
ambiguous terms. The owner decides the company's definitions.

## Typical tables

| Table | Type | Grain | Note |
|---|---|---|---|
| stock on hand | periodic snapshot | an item at a site (and lot, and status) on a day | a level: sum across sites on one day, never across days |
| stock movements | transaction fact | a receipt, an issue, a transfer, a correction | the sign or a movement type gives the direction; a transfer is two lines |
| purchase orders, sales orders, production orders | accumulating snapshot | an order line from entry to completion | several dates and quantities: ordered, confirmed, delivered, invoiced |
| deliveries, shipments | transaction fact | a line shipped or received | one order line can ship in parts: a bridge to the order |
| demand plan, forecast, supply plan | periodic snapshot | an item and site in a week or month, per version | a different grain and calendar than the actuals |
| items | dimension with a hierarchy | an item | item, group, brand or family; the base unit and the other units with their conversion factors |
| bill of materials | bridge | a component in a parent, with a quantity | a join through it multiplies rows: that is its purpose |
| sites, warehouses, suppliers, customers | dimensions | | a site opens, closes, or moves to another system |

## Rules that always hold

Each is a data quality check where the data allows it (`"dimension": "consistency"` unless
noted):

- Opening stock plus receipts minus issues, with corrections, equals closing stock,
  per item and site.
- The quantity that leaves one site in a transfer arrives at the other, or is in transit.
- Delivered is at most ordered, and invoiced is at most delivered, per order line,
  unless over-delivery is agreed.
- No step is dated before the previous step: order, confirmation, shipment, receipt.
- Stock is not negative (accuracy). If a system allows it, state that as metadata.
- The units of an item convert with one factor per pair of units, the same in every table.
- Every stock line, order line and plan line references an existing item and site.
- A snapshot has the date it claims: compare the newest stock date with the delivery
  (timeliness). It contains every site (completeness).

```sql read
SELECT <dimension> AS site, max(<time>) AS newest_stock_date, count(*) AS rows FROM <source>.<table> GROUP BY 1;
```

## Ambiguous terms: ask the owner

- **Stock**: on hand, or available (less reserved, blocked, in quality inspection);
  with or without stock in transit, on consignment or at a subcontractor.
- **Demand**: orders received, shipments made, or the forecast; with or without
  cancelled and returned lines.
- **On time, in full**: against the date the customer requested or the confirmed date;
  per order or per line; with which tolerance in days and in quantity.
- **Lead time**: from the order or from its confirmation; to shipment or to receipt;
  in calendar days or working days.
- **Stock cover** (days of supply): against past consumption or the forecast, over
  which horizon.
- **Forecast accuracy**: which error measure (the weighted absolute percentage error is
  the usual one), at which level (item, family, site), and at which forecast lead.
- **The value of stock**: at standard cost, moving average or first in, first out.
- **The planning week**: ISO weeks, the company's own calendar, or months.

## Additivity

- Movements and order quantities are additive. Stock is semi-additive: use the last
  level of the period, or its average.
- Quantities are additive only in one unit. Convert to the base unit, by item, before
  any sum. Across items, value is additive where quantity is not.
- Service level, fill rate, forecast accuracy, turnover and stock cover are ratios:
  recompute them from the summed parts at every level. An average of the items'
  percentages is a different figure.
- Plan and actual are two fact tables with different grains and calendars. Aggregate each
  to their common level, then compare them.

## Pitfalls

- **Item numbers** are text. One item has a number per system and a group number
  above them. Join them with the company's mapping, never by similarity.
- **A unit column next to the quantity** (piece, case, pallet, kilogram) means the
  column contains several units. Read the quantities per unit before you sum.
- **Lots and shelf life**: stock that expires is not available to the same demand.
- **A deleted or blocked item** stays in the tables: state whether the figures include it.
- **Exploding a bill of materials** multiplies quantities level by level. Check the
  result against a parent you can calculate by hand.
- **A late or repeated extract** looks like a day without movements.

## Reviewing an existing contract

Read the terms and checks of the contract and compare them with the lists above. Propose a
check for a rule that the data can prove and no check covers. Ask the owner about an
ambiguous term that the contract uses and does not define: give the possible definitions and
the effect of each on a figure. State the unit of a quantity or the additivity of a stock
figure as metadata where it is missing. Do not change what the owner decided.

```sql read
SELECT object_name, column_name, property, value, decided, measured FROM gloss.contract('<output>') WHERE part = '';
SELECT object_name, rule, severity, dimension FROM gloss.checks('<output>');
```
