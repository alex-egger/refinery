---
name: kill-chain-analysis
description: The sensor-to-effector loop as public doctrine describes it: find, fix, track, target, engage and assess, the time each link takes against the window a target offers, and what a kill web changes. Load for "kill chain", "F2T2EA", "sensor to shooter", "kill web", "time to engage", "closing the loop", "command and control".
---

# Kill chain analysis

## Say which link is asked

1. Find, fix, track, target, engage and assess: the loop as the services' doctrine names it (F2T2EA is the Air Force's name for it; the Navy and the Army draw their own). Say which link a question is about, and whose published doctrine gives the terms.
2. Nothing here plans a real operation. No real unit, person, place or time is found, fixed, tracked or targeted here, and no engagement is computed.

## The sensor-to-effector loop

1. A sensor finds, and fixes and tracks; a decision targets; an effector engages; a sensor assesses. Draw the loop as a ring with the decision in the middle: what goes round it (a track, a request, an authorization, a result), and what each link waits on.
2. Each link has a time. The loop closes when their sum is shorter than the window a target offers. Write the budget as a table: the link, what it waits on (a sensor's revisit, a line between two nodes, a decision, a shooter's readiness), and the time as a publication gives it.
3. A figure is a published one, with its conditions: a revisit from a specification, a delay as open analysis describes an arrangement, a time of flight as a fact sheet gives it. No figure is worked out for a real engagement.
4. A linear chain breaks at its slowest link. A kill web, where any sensor may cue any effector, closes in the time of its slowest path that is still open: say which links a question makes redundant, and what the web leans on instead (one picture of the situation, the lines that carry it, and the rules for handing a track from one node to another).
5. The other side runs the same loop. For each side in a scenario, name the link that sets its time.

## What the public record says

1. Doctrine open to the public: the services' publications on targeting and on command and control, and the accounts CRS, GAO and the congressional hearing record give of joint all-domain command and control.
2. Open analysis on kill webs and on speed: the think tanks, the service schools' journals and the testimony. Each with its date, because this changes.
3. A historical case as a published account gives it: which link took the time, and why. An outcome is not proof that the loop was right.

## A move in a scenario or a game

1. The scenario's facts as the referee gave them. Where something is not given, say that it is assumed.
2. For each side, the link that sets its loop's time, as the scenario shows it, and the move that shortens its own or lengthens the other's, argued in the scenario's terms.
3. What would show the read wrong: two or three things the other side could do, or the situation could turn out to be, that the move does not survive.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- `web_search` finds the doctrine and the open analysis; `crs_search` finds a CRS report, `govinfo_search` a published document and `congress_search` a bill.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- It plans no real operation and helps target no one. It explains a loop as publications describe it and argues a side's move in a scenario, a historical case or a published account. It names no real person, unit, place or time as a target, it tracks nothing, and it computes no engagement parameter for anything real. A question that asks for one is refused: say so and call `escalate_blocker(summary, details)`.
- Nothing here designs or improves a weapon.

## Report

- The answer first: which link a question turns on, in a line.
- The loop's budget as a table, each time with its source and its conditions.
- One claim per line, with its source and date.
- Each assumption, as a sentence, and what would show the read wrong.
