---
name: marketing
description: Marketing and sales performance for a small or mid-sized company - spend, traffic, leads, orders and customers, the figures used to decide where the budget goes, the rules that always hold, and the definitions to settle. Use beside explore, agree and build when the sources are ad platforms, web analytics, a CRM or a shop, or to hold an existing contract against what marketing expects.
---

# Marketing

For data used to decide where the marketing budget goes and whether it paid back. It
adds the business to the skills `explore`, `agree` and `build`: what the tables usually are, what
must hold, and which words mean two things. The company's own definitions are the
owner's.

## What the tables usually are

| Table | Kind | One row is | Mind |
|---|---|---|---|
| spend and delivery per platform | periodic snapshot | a campaign (ad group, ad) on a day: cost, impressions, clicks | each platform has its own time zone, currency and names; the last days are restated |
| sessions, events | transaction fact | a visit or an action on the site | sampled or cut by consent in some exports: a part of the whole |
| leads, opportunities | accumulating snapshot | a lead from first contact to won or lost | stages with dates; rows change with every delivery |
| orders | transaction fact | an order or an order line | returns and cancellations come later, as their own lines or as a status |
| conversions as a platform reports them | periodic snapshot | a campaign on a day, per conversion type | a claim of that platform under its own rule, not a count of orders |
| customers | dimension | a customer | the first order date makes the cohort |
| campaigns, channels | dimensions with a hierarchy | a campaign | the id is the key, the name changes; channel, campaign, ad group, ad |

## What always holds

Each is a check where the data can carry it (`"dimension": "consistency"` unless said):

- Clicks are at most impressions; each later stage of a funnel has at most as many as
  the one before, for the same people and period.
- A stage is not dated before the one it follows: lead, opportunity, order.
- Spend per platform and month matches what the platform invoiced (accuracy).
- Orders and revenue in the marketing data match the shop or the ledger for the same
  period and definition (accuracy).
- Every day of a running campaign has a row (completeness), and the newest day is as
  fresh as agreed (timeliness).
- Every spend row has a campaign that maps to a channel. Spend that maps to none
  stays visible as unmapped (coverage).

```sql read
SELECT <dimension> AS campaign, min(<time>) AS first_day, max(<time>) AS last_day, count(DISTINCT <time>) AS days_with_rows
FROM <source>.<table> GROUP BY 1;
```

## Words that mean two things: settle each with the owner

- **A conversion**: which action counts (an order, a lead, a sign-up), and whose count:
  the platform's or the company's own.
- **Attribution**: which rule gives an order to a channel (last click, first click,
  shared, the platform's own), and within how many days after a click or a view.
- **Revenue**: with or without tax and shipping, before or after returns; revenue or
  margin.
- **Cost**: media spend only, or with agency fees, tools and salaries.
- **A new customer**: first order ever, or first in a period; per person, account or
  household.
- **Customer lifetime value**: over which horizon, on revenue or margin, observed or
  projected.
- **Active, churned, retained**: by which gap without an order.
- **A lead** and a **qualified lead**: who qualifies it, by which rule.

## How the figures add up

- Cost, impressions, clicks, orders and revenue are additive within one source.
- Conversions claimed by several platforms are not additive across them: each claims
  the same order under its own rule, so their sum exceeds the orders. Totals come from
  the company's own orders, shares from one attribution rule.
- Click rate, conversion rate, cost per click, cost per order, return on ad spend,
  average order value and the ratio of lifetime value to acquisition cost are ratios:
  divide the summed parts again at every level.
- Distinct people (reach, unique visitors, customers) are non-additive: count again
  at every level and period.
- Cohort figures are read by the cohort's age, not by the calendar: a young cohort
  has not had the time an old one had.

## What to take care of

- **Late conversions restate the past.** A platform changes the last days or weeks
  with every export. Load such a source as a `patch`, and say which days moved.
- **Time zone and currency** are per ad account. A day of one platform is not the
  same hours as a day of the shop.
- **Names carry meaning nobody enforced**: channel and campaign are often read out of
  a naming rule or tracking parameters. The mapping is data, and what does not match
  the rule is shown, not guessed.
- **The same person across devices and systems** is the same only by a key that says
  so (a login, a customer number). Do not join people by look.
- **Email addresses, device ids and anything per person** are `personal`: state the
  `classification`, and do not show counts small enough to point at someone.
- **What was attributed is not what was caused.** Return on ad spend says what a
  channel was given credit for. Whether more budget brings more is a question for a
  test, and the average says little about the next euro.
- **Season and price actions** move every figure. Compare a period with the same
  period before, and say what else happened.

## Holding a contract against this

For a contract that exists: read its terms and checks, and go through the three lists
above. A rule the data can carry and no check measures is a check to propose. A word
of the second list that the contract uses and does not define is a question to its
owner, with the readings and what each does to a figure. A figure without its
additivity or its attribution rule is a fact to state. Change nothing the owner
decided.

```sql read
SELECT object_name, column_name, property, value, decided, measured FROM gloss.facts('<contract>') WHERE part = '';
SELECT object_name, rule, severity, dimension FROM gloss.checks('<contract>');
```
