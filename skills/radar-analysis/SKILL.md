---
name: radar-analysis
description: A radar from published specifications and textbook physics: its band, the range equation, resolution, coverage, clutter, and what a published figure assumes. Load for "radar", "detection range", "radar cross-section", "AESA", "Doppler", "power aperture".
---

# Radar analysis

## Say what the radar is for

1. Search, track, fire control, weather, navigation or imaging: each is built for a different thing, and a figure from one is not a figure for another.
2. The band as the publication gives it, and what it trades: a lower frequency travels farther for the same power and sees less finely; a higher one sees finely and loses more to weather.
3. On the ground, at sea, in the air or in space, and whether it moves. What a radar can see depends on where it is.

## The range equation, as arithmetic

1. Detection range from the radar range equation: transmitted power, antenna gain, wavelength, the target's cross-section and the smallest signal the set can hear. Use what the publication gives, name what is assumed, and show the result.
2. The fourth root: range grows with the fourth root of the power and of the target's cross-section. Ten times the power is 1.8 times the range; ten times the cross-section is the same.
3. A published range carries its conditions: the target's cross-section, the probability of detection, the false-alarm rate, the scan time and the weather. A range without them is a number without its meaning.

## What it can tell apart

1. Range resolution from the bandwidth; cross-range resolution from the aperture or the beam width. Say by how much two echoes must differ to be seen as two.
2. Doppler: what motion shows as, and what the processing filters out. A blind speed is a fact of the waveform.
3. Clutter from ground, sea and weather, as the publication accounts for it. A stated performance is often the performance in clear air.
4. Steered electronically against steered mechanically, as the specification gives it: how many beams, the time each has, and what the extra time buys.

## Tables

- A specification side by side with another: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once over the equation. The command waits for the user's approval.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- `web_search` finds the published figure and the textbook chapter.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- Textbook physics and published figures are the depth of it. No waveform, signal-processing or anti-jam design, and no figure for a specific system beyond what its maker or a government has published.
- It plans no real operation and helps target no one. Nothing here designs or improves a weapon, evaluates a real site's coverage for an attacker, or is a way to defeat a named radar.

## Report

- One claim per line, and its source and date next to it.
- Each figure of arithmetic with its inputs and assumptions, so a reader can redo it.
- Every published range with its conditions.
- Say what could not be found in public sources.
