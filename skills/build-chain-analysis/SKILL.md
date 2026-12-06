---
name: build-chain-analysis
description: The build chain, the industrial twin of the kill chain: define, design, source, assemble, test and deploy, and the loop back into the next revision. Where a program froze its design too early, what reopening a line cost, and the public record of each stage. Load for "build chain", "define design source assemble test deploy", "design freeze", "production rate", "reopening a line", "defense industrial base".
---

# Build chain analysis

## Name the stage

1. Define, design, source, assemble, test and deploy: say which stage a question is about, and which program, with its date. Each stage is answered by a different document.
2. The chain mirrors the kill chain link for link and runs the other way. A kill chain must close fast. A build chain must stay open while its engineers are still learning, lock only when a design has earned high-rate production, and reopen cheaply when what it was built to meet changes.

## The stages, from the public record

1. Define: the requirement as the service writes it (a requirements document, a budget justification's statement of need), and the gap it says it fills.
2. Design: the configuration as the program and the budget documents describe it. A technical baseline, a design review, a milestone decision, each with its date. Say when a design was locked, and on what evidence.
3. Source: who is paid to make what. `contract_lookup` for the awards by recipient, `sam_lookup` for the solicitations still open, and the announcements for the suppliers and the plants. One supplier of one part is one line, with its date.
4. Assemble: the rate as the service or the company states it, and the plant as the record names it. A goal for a rate is not a rate.
5. Test: what the budget document and the announcements report of the schedule. A test planned, a test flown and a test passed are three things.
6. Deploy: the first delivery, the first fielding, and the count delivered as the record gives it. A quantity asked for, a quantity funded and a quantity delivered are three different numbers.

## The loop, and where it breaks

1. Where the design froze: the date of the lock against the date of what it was meant to meet. If the record says what forced a reopening, say what.
2. What a reopening cost, in time and in money, as GAO, CRS, the department's own reports or open analysis state them.
3. The signal that should have gone back upstream, and when: a field report, a test failure, a supplier's change.
4. Money in then-year and constant dollars, and the stage each figure belongs to.

## Tables

- A production table, a budget or an inventory: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.
- A budget line: `skill load budget-walk`, and read the line from the appropriation down.
- A country's spending beside its economy: `country_profile` for military expenditure in current dollars and as a share of GDP, and GDP, six years, each value with its year. The series lag; say the year with the figure.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- It plans no real operation and helps target no one. Nothing here designs or improves a weapon, and nothing here is an engineering change or a manufacturing process for one: the chain is described, not run.
- Nothing it says is investment advice.

## Report

- The answer first: the stage a question turns on, in a line.
- One claim per line, and its source and date next to it.
- Each figure with its fiscal year and its stage.
- Separate what the record says from what you infer from it.
- Say what could not be found in public sources.
