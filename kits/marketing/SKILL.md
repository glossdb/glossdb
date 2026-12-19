---
name: marketing
description: Marketing and sales performance for a small or mid-sized company - spend, traffic, leads, orders and customers, the figures used to allocate the budget, the rules that always hold, and the definitions to agree on. Use when the sources are ad platforms, web analytics, a CRM or a shop, or to review an existing contract against what marketing expects.
---

# Marketing

Domain knowledge for data used to allocate the marketing budget and to measure its return:
the typical tables, the rules that always hold, and the ambiguous terms. The owner decides the
company's definitions.

## Typical tables

| Table | Type | Grain | Note |
|---|---|---|---|
| spend and delivery per platform | periodic snapshot | a campaign (ad group, ad) on a day: cost, impressions, clicks | each platform has its own time zone, currency and names; the latest days are restated |
| sessions, events | transaction fact | a visit or an action on the site | some exports are sampled or reduced by consent: a part of the total |
| leads, opportunities | accumulating snapshot | a lead from first contact to won or lost | stages with dates; rows change with every delivery |
| orders | transaction fact | an order or an order line | returns and cancellations arrive later, as separate lines or as a status |
| conversions as a platform reports them | periodic snapshot | a campaign on a day, per conversion type | the platform's claim under its own attribution rule, not a count of orders |
| customers | dimension | a customer | the first order date defines the cohort |
| campaigns, channels | dimensions with a hierarchy | a campaign | the id is the key, the name changes; channel, campaign, ad group, ad |

## Rules that always hold

Each is a data quality check where the data allows it (`"dimension": "consistency"` unless
noted):

- Clicks are at most impressions. Each later stage of a funnel has at most as many
  as the stage before, for the same people and period.
- No stage is dated before the previous stage: lead, opportunity, order.
- Spend per platform and month matches the platform's invoice (accuracy).
- Orders and revenue in the marketing data match the shop or the ledger for the same
  period and definition (accuracy).
- Every day of a running campaign has a row (completeness), and the newest day is as
  recent as agreed (timeliness).
- Every spend row has a campaign that maps to a channel. Spend without a channel
  is reported as unmapped (coverage).

```sql read
SELECT <dimension> AS campaign, min(<time>) AS first_day, max(<time>) AS last_day, count(DISTINCT <time>) AS days_with_rows
FROM <source>.<table> GROUP BY 1;
```

## Ambiguous terms: ask the owner

- **A conversion**: which action counts (an order, a lead, a sign-up), and whose count:
  the platform's or the company's own.
- **Attribution**: which rule assigns an order to a channel (last click, first click,
  shared, the platform's own), and within how many days after a click or a view.
- **Revenue**: with or without tax and shipping, before or after returns; revenue or
  margin.
- **Cost**: media spend only, or with agency fees, tools and salaries.
- **A new customer**: first order ever, or first in a period; per person, account or
  household.
- **Customer lifetime value**: over which horizon, on revenue or margin, observed or
  projected.
- **Active, churned, retained**: after how long without an order.
- **A lead** and a **qualified lead**: who qualifies it, by which rule.

## Additivity

- Cost, impressions, clicks, orders and revenue are additive within one source.
- Conversions reported by several platforms are not additive across them: each
  platform claims the same order under its own rule, so the sum exceeds the orders. Take
  totals from the company's own orders and shares from one attribution rule.
- Click rate, conversion rate, cost per click, cost per order, return on ad spend,
  average order value and the ratio of lifetime value to acquisition cost are ratios:
  recompute them from the summed parts at every level.
- Distinct people (reach, unique visitors, customers) are non-additive: count them again
  at every level and period.
- Read cohort figures by the age of the cohort, not by calendar date: a young cohort
  has had less time than an old one.

## Pitfalls

- **Late conversions restate earlier days.** A platform changes the last days or weeks
  with every export. Load such a source as a `patch`, and state which days changed.
- **Time zone and currency** are set per ad account. A day on one platform does not
  cover the same hours as a day in the shop.
- **Names follow a convention that nothing enforces**: channel and campaign are often
  parsed from campaign names or tracking parameters. Store the mapping as data. Report the
  names that do not match it; do not guess them.
- **One person across devices and systems** is identified only by an explicit key (a
  login, a customer number). Do not match people by similarity.
- **Email addresses, device ids and all data per person** are `personal`: state the
  `classification`, and do not show counts small enough to identify a person.
- **Attribution is not causation.** Return on ad spend states the credit a channel
  received. Whether more budget brings more orders needs a test, and the average
  says little about the next euro.
- **Seasonality and price promotions** change every figure. Compare a period with the
  same period of the previous year, and state what else happened.

## Reviewing an existing contract

Read the terms and checks of the contract and compare them with the lists above. Propose a
check for a rule that the data can prove and no check covers. Ask the owner about an
ambiguous term that the contract uses and does not define: give the possible definitions and
the effect of each on a figure. State the additivity or the attribution rule of a figure as
metadata where it is missing. Do not change what the owner decided.

```sql read
SELECT object_name, column_name, property, value, decided, measured FROM gloss.contract('<output>') WHERE part = '';
SELECT object_name, rule, severity, dimension FROM gloss.checks('<output>');
```
