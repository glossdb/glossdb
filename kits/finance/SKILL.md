---
name: finance
description: Finance and controlling for a small or mid-sized company - the ledger, receivables and payables, plan against actual, the figures a CFO and the controllers read, the rules that always hold, and the definitions to agree with them. Use when the sources are accounting or ERP data, or to review an existing contract against what finance expects.
---

# Finance

Domain knowledge for data that a CFO and the controllers use: the typical tables, the rules
that always hold, and the ambiguous terms. It says what to check and what to ask. It decides
nothing: the owner decides the company's definitions.

## Typical tables

| Table | Type | Grain | Note |
|---|---|---|---|
| journal lines (general ledger) | transaction fact | one line of a posting: account, amount, posting date | debit and credit are two columns or one signed amount; a reversal is a new line, not a deletion |
| balances (trial balance) | periodic snapshot | an account in a period | balance sheet accounts are levels; profit and loss accounts are movements, often delivered year to date |
| customer and supplier invoices | accumulating snapshot | an invoice from issue to payment | several dates: document, posting, due, paid; open items change with every delivery |
| payments, bank lines | transaction fact | a cash movement | one payment can settle several invoices: a bridge table |
| plan, budget, forecast | periodic snapshot | an account and cost centre in a month, per version | a coarser grain than the actuals; several versions exist in parallel |
| chart of accounts | dimension with a hierarchy | an account | account, group, line of the financial statement; the account type (asset, liability, equity, revenue, expense) determines the additivity |
| cost centres, profit centres, entities | dimensions | | they change over time: a cost centre moves to another department |

The fiscal calendar is a table. The fiscal year can differ from the calendar year, and
many ledgers have adjustment periods after period 12.

## Rules that always hold

Each is a data quality check where the data allows it (`"dimension": "consistency"` unless
noted):

- Debits equal credits, per posting and per period.
- The trial balance sums to zero; assets equal liabilities plus equity.
- Opening balance plus the movements of the period equals the closing balance, per account.
- A subledger (receivables, payables, stock, fixed assets) sums to its control account in
  the general ledger.
- Intercompany balances net to zero across the group.
- The bank account in the ledger matches the bank statement (accuracy).
- No posting is in a closed period, and no posting is dated after the delivery
  (timeliness).
- Document numbers of one series have no gaps and no duplicates (completeness,
  uniqueness). The same supplier, amount and date twice may be a duplicate payment.

```sql read
SELECT <period> AS period, sum(<measure>) AS should_be_zero FROM <source>.<table> GROUP BY 1 HAVING abs(sum(<measure>)) > 0.005;
```

## Ambiguous terms: ask the owner

- **Revenue**: before or after discounts, returns and rebates; with or without tax;
  recognized by invoice date, by delivery date or over the service period.
- **Margin**: gross margin, contribution margin (which costs are variable), EBITDA
  (which items are adjusted).
- **Cost**: actual, standard or allocated; the allocation key for overhead.
- **Exchange rate**: the rate of the transaction date, the period average or the closing
  rate. Profit and loss and balance sheet usually use different rates.
- **Working capital** and its days: DSO, DPO and DIO against which sales or cost, on the
  closing balance or the average, over how many days.
- **Overdue**: against the agreed due date or the extended one; the ageing buckets.
- **Actual against plan**: which plan version, and the level at which the two are compared.
- **The group**: which companies are consolidated, from which date, and what is eliminated.

## Additivity

- Movements (revenue, cost, cash flow) are additive. Balances (cash, receivables, stock,
  equity) are semi-additive: use the last value of a period, never the sum of the months.
- A year-to-date column is a level. The month is the difference from the previous month.
- Margins, rates and days are ratios: recompute them from the summed parts at every level.
- Convert amounts in several currencies before you sum them.
- Revenue and liabilities often have a negative sign in the ledger (a credit). A report
  shows them as positive. State in `derivation` where the sign is reversed.
- Plan and actual are two fact tables with different grains. Aggregate each to their
  common level, then compare them (the chasm trap).

## Pitfalls

- Salaries and all data per employee are `personal`: state the `classification`, and expose
  them only as agreed.
- A correction changes a closed period. State which periods a delivery restated: the owner
  has already reported those figures.
- Tax is a liability, not revenue: an amount that includes tax is a different measure.

## Reviewing an existing contract

Read the terms and checks of the contract and compare them with the lists above. Propose a
check for a rule that the data can prove and no check covers. Ask the owner about an
ambiguous term that the contract uses and does not define: give the possible definitions and
the effect of each on a figure. State the additivity or the sign of a measure as metadata
where it is missing. Do not change what the owner decided.

```sql read
SELECT object_name, column_name, property, value, decided, measured FROM gloss.contract('<output>') WHERE part = '';
SELECT object_name, rule, severity, dimension FROM gloss.checks('<output>');
```
