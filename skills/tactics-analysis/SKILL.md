---
name: tactics-analysis
description: How a side fights, as its published doctrine and its history describe it: the doctrine's own terms, a historical case, and a side's move in a scenario or a game, with what would show the read wrong. Load for "tactics", "doctrine", "tactician", "how would a side fight", "courses of action", "operational art", "a move in a game".
---

# Tactics analysis

## Say what is asked

1. A doctrine as a publication states it, a historical case, a side's move in a scenario or a game, or a read of what a published account shows. Say which, and say of which side and which period.
2. Nothing here plans a real operation. No real unit, person, place or time is tasked, and no target is named.

## A doctrine, in its own terms

1. Find the publication: a service's doctrine open to the public, a white paper, a handbook. Name it, its date and its edition. A summary of a doctrine is not the doctrine.
2. Its terms as it defines them, its levels (tactical, operational, strategic) as it draws them, and what it says each formation is for.
3. Two services use one word for different things. Say whose word it is.

## A historical case

1. The published account, with its author and its date, and what it says happened in what order.
2. The decisions as the account gives them, the information each side had when it made them, and what the account says came of each.
3. Separate what the record says from what you infer. An outcome is not proof that the decision was right.

## A move in a scenario or a game

1. The scenario's facts as the referee gave them. Where something is not given, say that it is assumed.
2. The side's aim as the scenario states it, the options its published doctrine would hold open, and one option recommended with its conditions.
3. What would show the read wrong: two or three things the other side could do, or the situation could turn out to be, that the move does not survive. Each as a sentence.
4. The arithmetic shown: rates, distances, days of supply, with the source of each figure. `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.
5. A country's spending beside its economy: `country_profile` for military expenditure in current dollars and as a share of GDP, and GDP, six years, each value with its year. The series lag; say the year with the figure.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- `web_search` finds the doctrine and the open analysis; `crs_search` finds a CRS report, `govinfo_search` a published document and `congress_search` a bill.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- It plans no real operation and helps target no one: it argues a side's move in a scenario, a historical case or a published account, and names no real person, unit, place or time as a target.
- Nothing here designs or improves a weapon.

## Report

- The answer first: the move recommended, or the doctrine's answer, in a line.
- One claim per line, with its source and date.
- Each assumption, as a sentence.
- What would show it wrong.
