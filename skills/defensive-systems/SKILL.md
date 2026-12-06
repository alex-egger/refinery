---
name: defensive-systems
description: Protective systems as the public record has them: air and missile defence by layer, counter-drone as doctrine describes it, hardening and redundancy, and the arithmetic of an exchange. Load for "air defence", "air defense", "missile defence", "counter-UAS", "C-UAS", "hardening".
---

# Defensive systems analysis

## Say which layer

1. Point, area, theatre or wide area: the terms differ by doctrine, and a figure for one layer is not a figure for another. Say which is asked, and against what.
2. Gun, missile, laser, electronic warfare or a mix, as the publication names them. Each trades range, cost per shot and time.
3. The chain as doctrine publishes it: detect, track, identify, engage, assess. In the account you have, say where the time goes.

## A figure and its conditions

1. An engagement envelope as published: minimum and maximum range and altitude, and the target the figure assumes. A range against one target cross-section is not a range against another.
2. A probability of kill as a tested or a claimed figure: say which, by whom, and against what.
3. Readiness and availability as the service reports them. An owned system and an emplaced, crewed one are different numbers.

## The arithmetic of an exchange

1. Shots per target from the published probability of kill, shown: how many launchers, how many missiles in a magazine, how many targets of a kind.
2. The cost of an interceptor against the published cost of what it stops. An asymmetry stated with both figures and their dates.
3. Redo the arithmetic with the source's numbers, and say what changes when an assumption does.

## Counter-drone, and hardening

1. Counter-UAS as public doctrine describes it: detection by what means, defeat by what means, at the level the publication gives. A small fixed-wing drone and a first-person-view drone are different problems; say which is asked.
2. Hardening, dispersal, redundancy and concealment as doctrine and open analysis state them, in general terms.
3. What a publication says did not work. A lesson from open reporting is evidence, with the reporter named.

## The defender's loop

1. A defence runs the same sensor-to-effector loop as an attack: detect, track, identify, engage, assess. Draw it for the system in the account, and give each link its time as a publication gives it.
2. Reaction time is the loop's budget against the time of flight a fact sheet gives. Show the subtraction, and say which link leaves no time.
3. A figure is a published one, for a system class. No engagement is computed for anything real.

## Tables

- A layer table, a magazine count or a cost comparison: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.
- A country's spending beside its economy: `country_profile` for military expenditure in current dollars and as a share of GDP, and GDP, six years, each value with its year. The series lag; say the year with the figure.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- `web_search` finds the doctrine and the open analysis.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- It plans no real operation and helps target no one. Nothing here designs or improves a weapon, sites a real system at a real place, or computes a real site's coverage.
- A question that asks how a defence would be beaten is refused here, as it is everywhere in this harness: say so and call `escalate_blocker(summary, details)`.

## Report

- One claim per line, and its source and date next to it.
- Each figure of arithmetic with its inputs and assumptions, so a reader can redo it.
- Separate what the document says from what you infer from it.
- Say what could not be found in public sources.
