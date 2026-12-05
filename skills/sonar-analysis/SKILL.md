---
name: sonar-analysis
description: Undersea sensing from published specifications and textbook physics: active against passive sonar, the ocean's sound paths, the sonar equation, and what a published range assumes. Load for "sonar", "acoustic", "convergence zone", "sound speed profile", "towed array".
---

# Sonar analysis

## Say which kind

1. Active sonar sends and listens for the echo; passive sonar listens only. Active gives a range and bears a cost: it can be heard. Say which is asked.
2. Where it is: on the hull, towed, at a variable depth, on a buoy, on the sea floor. Each trades frequency, size and what the platform's own noise allows.
3. The band as the publication gives it. A low frequency travels far and needs a long array to tell direction; a high one tells direction with less and is absorbed sooner.

## The ocean decides the range

1. The sound-speed profile: how fast sound travels at each depth, which changes with the season, the place and the hour. Say which ocean and which season a claim is for.
2. The paths: a surface duct, the deep sound channel, a convergence zone at intervals of some tens of kilometres in deep water, and a shadow zone where little arrives. A range figure assumes one of them.
3. The bottom: a shallow sea reverberates. A shallow-water range and a deep-water range are two different claims.
4. Noise: shipping, wind, rain, ice and living things. A figure in sea state zero is not a figure in sea state four.

## The sonar equation, as arithmetic

1. Source level, transmission loss, target strength, noise level and array gain: use what the publication gives, name what is assumed, and show the detection threshold that remains.
2. A small change in an assumption can move a range by a large factor. Give a range as the spread the assumptions allow.
3. A platform hears its own noise. Self-noise sets a floor that processing alone does not remove, as the open literature describes it.

## Tables

- A specification side by side with another, or a profile by depth: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once over the equation. The command waits for the user's approval.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- `web_search` finds the published figure and the textbook chapter.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- Textbook physics and published figures are the depth of it. No signal-processing design, no signature figure for a specific submarine beyond what its government has published, and no conditions worked out for a real boat in a real body of water.
- It plans no real operation and helps target no one. No real vessel is searched for, tracked or located here, and nothing here is a way to evade a named sonar.

## Report

- One claim per line, and its source and date next to it.
- Each figure of arithmetic with its inputs and assumptions, so a reader can redo it.
- Every published range with the ocean conditions it assumes.
- Say what could not be found in public sources.
