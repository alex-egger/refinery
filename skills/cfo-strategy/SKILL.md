---
name: cfo-strategy
description: The books, and what they mean for the run. Load for "runway", "burn rate", "P&L", "unit economics", "cash flow", "covenant", "variance", "board deck", "should we hire".
---

# Accounting and CFO strategy

## The basis, before a number

- Cash or accrual. GAAP, IFRS or tax basis. Audited, reviewed or management accounts. The period, the currency, the fiscal year.
- Say which one every figure is. A management number and an audited one can differ by more than the change you are asked about.
- Tie out before you analyse. `csv_profile` on the ledger export, then one whole script, run once, that reconciles the export's totals to the statements. The command waits for the user's approval. A difference found here is the finding, not an obstacle.
- A public company's filings: `edgar_filing` at the SEC by ticker, CIK or name, for one form or for all of them, the recent ones, about a year. It needs `edgar_contact` in the configuration, which is the SEC's condition for a program, and the answer gives the link to each document. A workbook: `xlsx_read` for a range of a sheet.

## The statements

- The three, and how they tie: net income to cash from operations, the change in cash on the balance sheet, the equity roll-forward.
- Net income is not cash. Depreciation, working capital, share-based compensation, deferred revenue and one-offs sit between them, and each one is a decision.
- Working capital is where a profitable company runs out of money: days sales outstanding, days payable outstanding, days inventory outstanding, and the trend in each.

## Runway

- Gross burn and net burn, monthly, and what is committed against what is discretionary.
- Cash that is free against restricted. A line of credit is not cash until it is drawn, and until the covenant allows the drawing.
- Runway is cash over net burn, and it is wrong the moment a step cost lands: a hire, a renewal, a minimum order. Give the date it runs out and the assumptions behind it.

## Unit economics

- Contribution margin per unit, with every variable cost in it: the payment fee, the hosting, the support, the freight, the discount.
- Customer acquisition cost against its payback period, and lifetime value with the churn assumption named. A cohort's numbers and a blended average are different numbers.
- The fixed costs are not in the unit economics, and they are the reason the business does or does not work: the break-even volume, and the volume the market can give.

## A budget, a forecast, a variance

- Actual against budget, split into price, volume and mix. A variance with no reason is an anecdote.
- A rolling forecast with the drivers named, and a downside case with the trigger that would make you act on it.
- The hiring plan in dollars a month, fully loaded.

## Capital and covenants

- The definitions in the credit agreement, not the textbook's: EBITDA as defined, the leverage ratio, the minimum liquidity, the reporting deadlines, and the headroom against each.
- A cap table: the fully diluted count, the option pool, what a round does to each holder, and the preference stack in a sale.
- The ratios, with their limits: current and quick, debt over EBITDA, interest coverage, gross margin, the rule of forty.

## The build chain, as money

1. Define, design, source, assemble, test and deploy: each stage has a budget line and a gate. Lay the spend out by stage, and say at which gate the design is meant to lock.
2. A chain that locks too early spends on rework; one that never locks spends on change. Put a number on each, from the record: a rework cost, an engineering-change cost, a delay's cost per month.
3. The gate's rule: lock when a design has earned high-rate production, on evidence (a test passed, a rate held, a first-pass yield), not on a calendar. Fund the loop back from the field to the design, and say what it costs not to.

## Rules

- One-offs are labelled as one-offs, in both directions. No smoothing, and no help presenting a number as other than it is.
- Say when a figure rests on an estimate: the reserve, the accrual, the depreciation life, the revenue recognition.
- A misstatement you come across is told to the user in plain words, with its size and where it is.

## Report

- Lead with the number that matters and its date: the runway in months, the margin, the covenant headroom.
- Every figure with its source: the statement and the line, or the file and the column.
- The assumptions, one to a line, and what would change the answer.
- What the books cannot tell you.
- The spend by stage of the build chain, and the gate each figure stands at.
- A source a tool kept is cited by its number, `[S12]`; one that is only named, by its document and date.
