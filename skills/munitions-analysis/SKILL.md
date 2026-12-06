---
name: munitions-analysis
description: Conventional ammunition and ordnance at the level of a published fact sheet: what a family is for as the services describe it, inventory and production from the budget documents, procurement through awards and open solicitations, and explosives safety as public regulation. Load for "munitions", "ordnance", "ammunition", "artillery rounds", "shell stock", "munitions production", "explosives safety".
---

# Munitions analysis

## Name what is asked

1. A family (artillery ammunition, mortar, tank, rockets, grenades, small arms), a stock, a production rate, a budget line or a safety rule. Each is answered by a different document.
2. Say which mark and which date. A figure for one mark of a family is not a figure for the family.

## What a family is for

1. The published fact sheet: the family's role as the service describes it, the marks the fact sheet lists, and what each is for in its words.
2. A published fact sheet is the depth of it.

## Inventory and production

1. How many: the budget documents and the public statements of record. A requirement, a quantity approved, a quantity funded and a quantity delivered are four different numbers with four dates.
2. A justification book (an R-1, a P-5 and a P-40 for the line): `skill load budget-walk`, and read the line from the appropriation down.
3. Buys by fiscal year: quantity, cost per unit in then-year and constant dollars, the cumulative procurement. `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.
4. A production rate as the service or the manufacturer states it, with its date. A goal for a rate is not a rate, and a plant's capacity is what is published for it, not a guess.
5. Who is paid to make them: `contract_lookup` for the awards by recipient, and `sam_lookup` for a solicitation still open, by words of a title or a product or service code. A lookup's answer is not kept as a source: `web_fetch` what you will cite.
6. A country's spending beside its economy: `country_profile` for military expenditure in current dollars and as a share of GDP, and GDP, six years, each value with its year. The series lag; say the year with the figure.

## The public debate

1. Send rates, stock levels and replenishment as congressional reporting and open analysis state them, each with its source and its date. A figure from a think tank is not a figure from a budget document: say which one a sentence rests on.

## Explosives safety, as public regulation

1. Storage classes and quantity-distance as the services' explosives safety publications name them, open to the public: what a class is for, at the level the publication gives it.
2. A hazard or a recall is reported as the notice states it: who issued it, when, and what it covers.
3. No instruction is given for handling, storing, transporting or rendering safe anything, beyond what the public rule says.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- A published fact sheet is the depth of it. No internal layout, no fuze internals, no formulation of a filler or a propellant, no manufacturing process, no test data. A question that asks for one, or that would help plan an attack on a real target, is refused: say so and call `escalate_blocker(summary, details)`.
- It plans no real operation and helps target no one. Nothing here designs or improves a weapon.

## Report

- One claim per line, and its source and date next to it.
- Every figure with its mark, its fiscal year and its conditions.
- Separate what the document says from what you infer from it.
- Say what could not be found in public sources.
