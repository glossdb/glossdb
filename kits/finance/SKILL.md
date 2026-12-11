---
name: finance
description: Finance and controlling for a small or mid-sized company - the ledger, receivables and payables, plan against actual, the figures a CFO and their controllers read, the rules that always hold, and the definitions to settle with them. Use beside explore, agree and build when the sources are accounting or ERP data, or to hold an existing contract against what finance expects.
---

# Finance

For data whose readers are a CFO and their controllers. It adds the business to
the skills `explore`, `agree` and `build`: what the tables usually are, what must hold, and which
words mean two things. It names what to look for and to ask. It decides nothing: the
company's own definitions are the owner's.

## What the tables usually are

| Table | Kind | One row is | Mind |
|---|---|---|---|
| journal lines (general ledger) | transaction fact | one line of a posting: account, amount, posting date | debit and credit as two columns or as a sign; a reversal is a new line, not a deletion |
| balances (trial balance) | periodic snapshot | an account in a period | balance sheet accounts are levels; profit and loss accounts are movements, often delivered year to date |
| customer and supplier invoices | accumulating snapshot | an invoice from issue to payment | several dates: document, posting, due, paid; open items change with every delivery |
| payments, bank lines | transaction fact | a movement of cash | one payment can settle several invoices: a bridge |
| plan, budget, forecast | periodic snapshot | an account and cost centre in a month, per version | coarser than the actuals; several versions side by side |
| chart of accounts | dimension with a hierarchy | an account | account, group, line of the statement; the type (asset, liability, equity, revenue, expense) says how it adds up |
| cost centres, profit centres, entities | dimensions | | they change over time: a cost centre moves to another department |

The fiscal calendar is a table: the fiscal year need not be the calendar year, and
many ledgers have adjustment periods after the twelfth.

## What always holds

Each is a check where the data can carry it (`"dimension": "consistency"` unless said):

- Debits equal credits, per posting and per period.
- The trial balance adds up to zero; assets equal liabilities plus equity.
- Opening balance plus the period's movements equals the closing balance, per account.
- A subledger (receivables, payables, stock, fixed assets) adds up to its control
  account in the ledger.
- Balances between the group's own companies cancel out across the group.
- The bank account in the ledger matches the bank statement (accuracy).
- Nothing is posted into a closed period, and nothing is dated after the delivery
  (timeliness).
- Document numbers of one series have no gaps and no repeats (completeness,
  uniqueness). The same supplier, amount and date twice is a possible double payment.

```sql read
SELECT <period> AS period, sum(<measure>) AS should_be_zero FROM <source>.<table> GROUP BY 1 HAVING abs(sum(<measure>)) > 0.005;
```

## Words that mean two things: settle each with the owner

- **Revenue**: before or after discounts, returns and rebates; with or without tax;
  by invoice date, delivery date or over the period of the service.
- **Margin**: gross margin, contribution margin (which costs are variable), EBITDA
  (which items are adjusted out).
- **Cost**: actual, standard or allocated; by which key overhead is allocated.
- **The exchange rate**: of the day of the transaction, the period's average, or the
  closing rate. Profit and loss and balance sheet usually use different ones.
- **Working capital** and its days: DSO, DPO and DIO against which sales or cost, on
  the closing balance or the average, over which days.
- **Overdue**: against the due date as agreed or as extended; the ageing buckets.
- **Actual against plan**: which version of the plan, and at which level the two meet.
- **The group**: which companies are in, from when, and what is eliminated.

## How the figures add up

- Movements (revenue, cost, cash flow) are additive. Balances (cash, receivables,
  stock, equity) are semi-additive: the last value of a period, never the sum of months.
- A year-to-date column is a level. The month is the difference to the month before.
- Margins, rates and days are ratios: divide the summed parts again at every level.
- Amounts in several currencies are not summed before conversion.
- Revenue and liabilities often carry a negative sign in the ledger (a credit).
  A report shows them positive. State where the sign turns (`derivation`).
- Plan and actual are two facts at two grains. Aggregate each to the level where
  they meet, then put them side by side (the chasm trap).

## What to take care of

- Salaries and anything per employee are `personal`: state the `classification`, and
  serve them only as agreed.
- A correction changes a closed period. Say which periods a delivery restated; the
  owner has reported those figures already.
- Tax is a liability, not revenue: amounts with tax inside are a different measure.

## Holding a contract against this

For a contract that exists: read its terms and checks, and go through the three lists
above. A rule the data can carry and no check measures is a check to propose. A word
of the second list that the contract uses and does not define is a question to its
owner, with the readings and what each does to a figure. A measure without its
additivity or its sign is a fact to state. Change nothing the owner decided.

```sql read
SELECT object_name, column_name, property, value, decided, measured FROM gloss.facts('<contract>') WHERE part = '';
SELECT object_name, rule, severity, dimension FROM gloss.checks('<contract>');
```
