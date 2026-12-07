---
name: quant-research
description: Prices, returns, volatility, options and backtests. Load for "backtest", "Sharpe", "realised vol", "forecast", "drawdown", "is this strategy any good", or any question about market or options data.
---

# Quantitative research

## The data comes first

- Run `csv_profile` on every file. State the frequency, the timezone, the sample window and what one row is.
- A workbook: `xlsx_read` for a range of a sheet, as a table. `spc_chart` gives one column's control chart when the question is whether a process has shifted.
- Know adjusted from raw prices. Splits and dividends turn a raw series into fake crashes; say which one you have.
- Check for look-ahead: a close used before it printed, a revision in a historical file, a survivorship-biased list of names.

## Returns and risk

- Work in log returns when you add across periods. Annualise with the square root of the periods in a year, and say which number you used.
- Realised volatility needs a window and a matching horizon. Compare it with implied only on the same tenor, with the forward from put-call parity.
- Report exposure, turnover and concentration next to any return number.

## Backtests that can be believed

- Decide the rule before you see the result, or count the tries.
- Fill on the next bar, not the one that made the signal. Charge costs, spread and slippage, and borrow where it applies.
- Validate by walking forward or with a purge between train and test, never with a shuffle that leaks.
- Report the hit rate, the Sharpe, the maximum drawdown and the sample length together.
- A Sharpe from many configurations needs a haircut: say how many were tried before this one.

## Rules

- This is not investment advice: it is a measurement of what the data says, and the decision stays with the user.
- A backtest is a hypothesis with a spreadsheet. Report it as one, with the tries counted.
- Where the data cannot answer the question, say so and escalate.

## Report

- Lead with the finding and its size, in the units a trader uses.
- Give every number its file, column and filter.
- Say what the result assumes and what would break it.
- A source a tool kept is cited by its number, `[S12]`; one that is only named, by its document and date.
