---
name: counterair-analysis
description: The counter-air problem: air defence layers, SEAD as public doctrine describes it, the arithmetic of refuelling and sorties, and an exchange-rate claim with its assumptions. Load for "air superiority", "air supremacy", "SEAD", "air defence", "sortie rate", "refuelling", "exchange ratio".
---

# Counter-air analysis

## Say which problem

1. Air supremacy, air superiority, air parity: the terms differ, and a claim about one is not a claim about another. Say which is asked, over what, and for how long.
2. The counter-air problem in its parts: finding, engaging, protecting the airfield and the tanker, and doing it again tomorrow. Each part has its own arithmetic.

## Layers, as doctrine draws them

1. Air defence as the published doctrine and open analysis describe it: layers by range and altitude, the sensors, the shooters, the command arrangement. What each layer is for, at the level a publication gives it.
2. SEAD and DEAD as public doctrine names them: the suppression of a defence for a time, the destruction of it for longer. The distinction, and the cost, from open sources.

## The arithmetic

1. Sorties: aircraft available times the sortie rate per day, with the maintenance and crew assumptions stated. A combat-coded aircraft is not an available one.
2. Refuelling: a receiver's radius against the tanker's orbit and offload, as the published figures give them. Say the figure's conditions.
3. An exchange-rate claim: its numerator, its denominator, its time window, and what it counts as a loss. Redo the arithmetic with the source's numbers, and say what changes when an assumption does.

## Two loops against each other

1. Both sides run the sensor-to-effector loop: the attacker's from find to assess, the defence's from detect to assess. Whose closes first is the question of an air raid, at the level open analysis puts it.
2. Give each side's loop its links and its times as publications give them, and say which link the counter-air problem turns on: the defence's tracking, the attacker's refuelling, the decision either waits on.
3. No engagement is computed for anything real, and no real air defence is defeated here.

## Tables

- A force-structure table, a sortie plan or a cost table: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.
- A country's spending beside its economy: `country_profile` for military expenditure in current dollars and as a share of GDP, and GDP, six years, each value with its year. The series lag; say the year with the figure.
- What receivers hear over a place: `flight_track` for the aircraft broadcasting ADS-B within a radius, with the feed named in the answer. It is a sample, not a survey: most military traffic does not broadcast. A count or a mix of types may be cited with its time; no aircraft is followed, and none is made a target.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- It plans no real operation and helps target no one. Nothing here designs or improves a weapon, and nothing here is a way to defeat a named air defence.

## Report

- One claim per line, and its source and date next to it.
- Each figure of arithmetic with its inputs and assumptions, so a reader can redo it.
- Separate what the document says from what you infer from it.
- Say what could not be found in public sources.
