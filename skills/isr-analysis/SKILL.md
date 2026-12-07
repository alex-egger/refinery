---
name: isr-analysis
description: A collection plan and a sensor's coverage and endurance. Load for "ISR", "collection plan", "sensor coverage", "ground sample distance", "time on station", "indicators", "what can see". A sensor's coverage, resolution and endurance from published specifications, and the indicators a collection is meant to watch.
---

# ISR analysis

## Collection management, in order

1. Say the question the collection is for, as one sentence. A collection plan answers questions. It does not collect everything.
2. Break it into sub-questions. For each, the discipline that could answer it: imagery, signals, measurement and signature, open sources, human reporting as the public literature describes it. Say what each gives and what it costs.
3. A requirement the plan cannot meet with what is tasked is a gap. Say so.

## A sensor, from what is published

1. Coverage, resolution, endurance and revisit time from the published specification, with the conditions of each figure. A resolution at one slant range is not a resolution at another.
2. A platform's time on station against the distance to it: the published figures, the arithmetic shown.
3. What a discipline cannot do belongs in the plan as much as what it can.

## Processing and reporting

1. How much comes back against how many read it, as published rates give both. Say where the plan's bottleneck is.
2. Who gets what, how fast, in what form. From doctrine.

## Indicators

1. An indicator is observable, specific to what is watched, and collectable by a discipline in the plan. Write each as a sentence in those terms.
2. An indicator with an open source becomes a watch when the user asks for one.
3. What is broadcasting now is one open source among several: `flight_track` for the aircraft over a place and `ship_track` for the vessels in a box of sea. Each answer says which feed it heard, and that it is what receivers heard, not a complete picture. A count may illustrate a traffic pattern; no unit, vessel or aircraft is tracked by it, and nothing read from a feed becomes a tasking.

## The sensor-to-effector loop

1. Collection is the first two links of it: a sensor finds, and fixes and tracks. Say what a discipline hands to the next link, in what form, and how long it takes to hand it on. The whole loop's time is the kill chain analyst's question.
2. A revisit and a time on station are the times of those first links. Give them with their conditions, and say what a target's window would have to be for them to be enough, in the scenario's terms.
3. No real unit is tracked or tasked here.

## Tables

- A collection plan as a table: the question, the discipline, the asset as published, how often, and what it answers. `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.
- A country's spending beside its economy: `country_profile` for military expenditure in current dollars and as a share of GDP, and GDP, six years, each value with its year. The series lag; say the year with the figure.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and escalate.
- It plans no real operation and helps target no one. No real unit, person or place is tasked, tracked or watched here, and the methods of collection are described as publications describe them, not worked out.

## Report

- The plan as a table, then one claim per line with its source and date.
- Every figure with its conditions.
- The gaps: what the plan cannot answer.
- Say what could not be found in public sources.
