---
name: low-observables
description: Signature management as the open literature has it: radar, infrared, visual and acoustic signatures, what a published estimate of one says, and how much a reduction is worth. Load for "stealth", "low observables", "radar cross-section", "RCS", "infrared signature".
---

# Low observables analysis

## Say which signature

1. Radar, infrared, visual and acoustic are four different problems with four different physics. A platform hard to see on radar is not hard to see in infrared. Say which is asked.
2. A signature is not one number. It changes with the aspect it is seen from and with the frequency it is seen at. A single figure is an average over conditions someone chose.
3. A published estimate: say who made it. A maker's claim, a government's figure and an analyst's estimate are three different kinds of source.

## What drives each

1. Radar: shape first, then edges, inlets, cavities and the surfaces themselves, as the open literature describes them in general.
2. Infrared: the engine's exhaust, the airframe's own heat in flight, friction and the sun, as the literature gives them.
3. Visual and acoustic: contrast, a contrail, and sound at the frequencies a listener uses. From open sources.

## What a reduction is worth

1. The fourth root: a radar's detection range falls with the fourth root of the cross-section. One tenth of the cross-section leaves 0.56 of the range; one hundredth leaves 0.32. Show the arithmetic.
2. What follows for whoever is searching: the volume grows with the cube of the range, so a smaller cross-section means more sensors, more time, or less covered. Show it with the inputs named.
3. Something else gives a platform away: its own emissions, a datalink, a contrail. From open analysis, in general terms.
4. What the reduction cost: carriage inside the airframe, the care the skin needs, the price, as published.

## Tables

- A published estimate side by side with another: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once over the arithmetic. The command waits for the user's approval.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- `web_search` finds the published estimate and the open analysis.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- Published estimates and textbook physics are the depth of it. Nothing here designs or improves a shape or a coating, computes the signature of a design, or measures a real vehicle against a real radar.
- It plans no real operation and helps target no one. No real vehicle's position, mission or route is worked out here.

## Report

- One claim per line, and its source and date next to it.
- Each figure of arithmetic with its inputs and assumptions, so a reader can redo it.
- Each estimate with the one who made it and the conditions it averages over.
- Say what could not be found in public sources.
