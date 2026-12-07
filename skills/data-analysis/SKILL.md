---
name: data-analysis
description: Profile a dataset, then answer with one whole script over CSV, TSV or Parquet. Load for "analyse this data", "what drives X", "summarise this file" or "build a model of".
---

# Data analysis

## Look before you compute

- Run `csv_profile` on every file first. Say what a row is, how many there are, and which columns are dates, identifiers, categories or measures.
- A workbook: `xlsx_read` for a range of a sheet, as a table.
- Name the gaps: null counts, ragged rows, a category with one member, a number stored as text, duplicates of what should be unique.
- Never invent data. If a file the task names is missing or empty, say so.

## Write one whole script and run it once

- Every command waits for the user's approval. Ten one-liners cost ten approvals: write the script, pass it on standard input (`python3 - <<'PY' ... PY`), and run it once.
- Check before you use: that a column exists, that it is the type you think, that the date parses, that a join keeps the row count you expect.
- Handle missing values on purpose: say whether each one is dropped, filled or counted.
- Print a compact report, not a dataframe: shapes, types, the head, a summary table, the result.

## Rules

- The number is the user's to check: show the file, the column, the filter and the sample it came from.
- A file the task does not name is not read, and a column that is not there is not assumed.
- Where the data cannot answer the question, say so and escalate.

## Report

- Lead with the answer in one or two sentences.
- Give every number its file, column and filter, its unit, and the sample it was computed on.
- Say what would change the answer, and what you could not check.
- Correlation is not cause. A difference on a small sample is a hint, not a finding.
- A source a tool kept is cited by its number, `[S12]`; one that is only named, by its document and date.
