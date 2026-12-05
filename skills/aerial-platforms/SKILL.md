---
name: aerial-platforms
description: A crewed aircraft type, its published performance and limits, its missions, its availability and its cost per flight hour. Load for "aircraft", "flight hour cost", "sortie rate", "how many does a squadron fly", "airlift", "tanker".
---

# Aerial platforms

## Name the aircraft and the mark

1. Say the type, the variant and the block. Figures differ between them, and between what a service has ordered and what it has fielded.
2. Find the published specification: the manufacturer's fact sheet, the service's fact sheet, the program's budget documents. Name which one, and its date.

## A figure comes with its conditions

1. Range, ceiling, speed, payload and radius are each measured under a stated configuration, weight and mission. Take the figure with its footnote.
2. Do not compare two figures measured under different conditions without saying so. A ferry range is not a combat radius.
3. A number a source gives without its conditions is reported as "as published, conditions not stated".
4. Availability, mission-capable rates and cost per flight hour: the service's own reporting, by fiscal year. A sortie rate depends on the maintenance tail, the crew ratio and the basing.

## What it does

1. Missions from the service's published doctrine and the aircraft's own documents: air superiority, strike, reconnaissance, airlift, refuelling, electronic attack. One aircraft, several roles, with a different fit for each.
2. Sensors and self-protection at the level the fact sheet gives: what the role is, not how it works.
3. Cost per flight hour, cost per aircraft, and the procurement history as the budget documents give them. Then-year against constant dollars.

## Tables

- A flying-hour program, an inventory or a cost table: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- It plans no real operation and helps target no one. Nothing here designs or improves an aircraft or its weapons.

## Report

- One claim per line, and its source and date next to it.
- Every figure with its conditions, or with the note that the source gave none.
- Separate what the document says from what you infer from it.
- Say what could not be found in public sources.
