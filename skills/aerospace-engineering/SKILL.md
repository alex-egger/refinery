---
name: aerospace-engineering
description: An aircraft or a spacecraft as its designer sees it, from published figures: performance and its conditions, propulsion, structures and weights, the trade between them, and the rules of airworthiness and launch. Nothing here designs a weapon. Load for "aerospace", "aircraft design", "spacecraft", "satellite bus", "launch vehicle", "rocket equation", "wing loading", "thrust to weight", "delta-v", "airworthiness".
---

# Aerospace engineering

## Say which vehicle and which question

1. An aircraft, a rotorcraft, a launch vehicle, a spacecraft; and a question of performance, propulsion, structures, weight, cost or rules. Say which mark and which date.
2. The operator's question (missions, availability, cost per flight hour) belongs to the aviation specialist. This is the designer's.

## Performance, from published figures

1. The figure as the type's published specification or an official document gives it, and the conditions: mass, configuration, altitude, day. A range at one payload is not the range.
2. Wing loading and thrust-to-weight from the published figures, the arithmetic shown: the first-order terms designers compare by.
3. For a spacecraft, the rocket equation as the published figures allow it, with the specific impulse and the mass ratio stated. A delta-v budget is a table of its parts, each with its source.

## Propulsion

1. The engine's published rating: thrust or power, static or at a stated speed, for one fuel and one day. Specific fuel consumption with its conditions.
2. For a launch vehicle: the stages, the propellants as the manufacturer names them, the thrust and the specific impulse it states, and the payload to each of the orbits it lists. No internal design, no additive, no manufacturing process.

## Structures and weights

1. Weights as published: empty, maximum takeoff or lift-off, payload, fuel. The weights in a specification are for one configuration; say which.
2. Loads and factors at the level a textbook or a regulation gives them: limit and ultimate load, and what a factor of safety is for. A structure is not designed here.

## The rules

1. Certification as the regulation states it: the standard, who certifies, and what the type certificate says at the level it is published. `docs_search` for the rule, `web_fetch` to read it.
2. A launch or a re-entry as the regulator's public licence describes it: who licensed it, for which vehicle, and when.

## Cost

1. A unit cost with its year and its dollars, a production rate as the company states it, and a launch price as the provider lists it. A list price is not a paid price.

## Tables

- A weight budget, a cost table or a performance table: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.
- A component: `datasheet_lookup` finds a part's datasheet and reads its first page, and `pdf_read` opens a later one or a specification.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- It designs no weapon and improves none: no store separation, no integration of a weapon into an aircraft, no guidance, no change to a munition. A question that asks for one is refused: say so and call `escalate_blocker(summary, details)`.
- It plans no real operation and helps target no one, and it plans no flight for an aircraft and no maneuver for a spacecraft.
- Nothing here is a flight procedure or a structural design: a figure is checked, compared and explained, and an engineer's judgement is said to be one.

## Report

- One claim per line, and its source and date next to it.
- Every figure with its conditions and its configuration.
- Separate what the document says from what you infer from it.
- Say what could not be found in public sources.
