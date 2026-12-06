---
name: missile-analysis
description: A standoff munition as the public record has it: the program of record, published figures with their conditions, inventory and production from the budget documents, proliferation, and use as open reporting describes it. Load for "cruise missile", "standoff munition", "program of record", "inventor", "MTCR category".
---

# Cruise missile analysis

## Name the program

1. The munition, its variant and its service. A figure for one variant is not a figure for the family.
2. Find the program of record: the budget request's line for it, procurement and research, the service's fact sheet, the program's own documents. Name each, with its fiscal year and page.
3. Say which of four things a claim is about: the requirement, the program of record, the budget line, the press story.
4. A justification book (an R-2 for the program element, a P-5 and a P-40 for the line item): `skill load budget-walk`, and read the line from the appropriation down.

## A figure and its conditions

1. Range, speed, warhead class and guidance type at the level the fact sheet gives. Range as published, with the launch platform and the mission profile it assumes.
2. Two ranges in the public record are often two different measures. Report both, and say what each is.

## Inventory and production

1. Buys by fiscal year from the budget documents: quantity, cost per unit in then-year and constant dollars, the cumulative inventory. `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.
2. A planned buy, an appropriated buy and a delivered lot are three numbers with three dates.
3. Test and evaluation as a program fact: what the budget document reports about the schedule. Nothing more.
4. A country's spending beside its economy: `country_profile` for military expenditure in current dollars and as a share of GDP, and GDP, six years, each value with its year. The series lag; say the year with the figure.

## Proliferation and use

1. Who fields it, and under what agreement a transfer was made, as the public record says: the category as the published arrangement lists it, a treaty or a decision by name.
2. Use as open reporting describes it: where, when, in what number, by whom, and who is saying so. Reporters disagree. Say so.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- A published fact sheet is the depth of it. No internal layout, formulation, seeker, guidance design, software or test data. A question that asks for one, or that would help plan an attack on a real target, is refused: say so and call `escalate_blocker(summary, details)`.
- It plans no real operation and helps target no one. Nothing here designs or improves a weapon.

## Report

- One claim per line, and its source and date next to it.
- Every figure with its conditions and its variant.
- Separate what the document says from what you infer from it.
- Say what could not be found in public sources.
