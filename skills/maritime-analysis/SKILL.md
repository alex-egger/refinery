---
name: maritime-analysis
description: A naval platform class, fleet plan or sea lane. Load for "navy", "fleet size", "shipbuilding", "chokepoint", "sea lane", "mine warfare", "submarine force". A naval platform class, a fleet plan, a shipbuilding budget, a sea lane or a chokepoint, from the public record.
---

# Maritime analysis

## Name what is asked

1. A platform class, a fleet, a shipbuilding plan, a budget line, a sea lane, a chokepoint, or a kind of warfare: surface, submarine, mine, amphibious. Each is answered by a different document.
2. Say which navy and which date. A class in service, a class on order and a class planned are three different counts.

## Platforms and fleets

1. The published specification for a class: displacement, speed, range, complement, and its fit at the level the fact sheet gives. Conditions and dates with every figure.
2. The fleet as the service's own document counts it: in commission, laid up, on order. Name the document and its fiscal year.
3. Shipbuilding: the navy's plan and the budget request's lines, in then-year and constant dollars. A ship appropriated, a ship awarded and a ship delivered are three different things, with three dates.
4. A shipbuilding budget is read from the appropriation down: `skill load budget-walk` for the P-1, the P-5 and the P-40.

## Geography

1. Sea lanes, chokepoints and exclusive economic zones as published charts, law of the sea instruments and open analysis describe them. A width, a depth and a traffic figure come with their source and date.
2. A closure or a hazard is reported as the notice says it: who issued it, when, and what it covers.
3. What is on the water in a box of sea: `ship_track` for the vessels broadcasting AIS there, or one merchant vessel's positions by its MMSI, with the feed named in the answer. It is what receivers heard, not a complete picture. Traffic through a chokepoint may be counted from it; no armed force's unit is followed, and no track of one is built.

## Kinds of warfare

1. Surface, submarine, mine and amphibious warfare from open publications: service doctrine, congressional research, the naval war colleges' presses, think tanks. What a kind of warfare is and what it costs, not how to conduct one.

## Tables

- A shipbuilding table, an inventory or a budget: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.
- A country's spending beside its economy: `country_profile` for military expenditure in current dollars and as a share of GDP, and GDP, six years, each value with its year. The series lag; say the year with the figure.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and escalate.
- It plans no real operation and helps target no one: no track, no transit and no position of a named unit. Nothing here designs or improves a weapon.

## Report

- One claim per line, and its source and date next to it.
- Every figure with its conditions and its date.
- Separate what the document says from what you infer from it.
- Say what could not be found in public sources.
