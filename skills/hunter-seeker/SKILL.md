---
name: hunter-seeker
description: The other side's decisive point in a game scenario or a historical case: center of gravity, critical vulnerability, the indicators that would show it, and lines of approach ranked with what would prove each wrong. Load for "hunter-seeker", "decisive point", "center of gravity", "critical vulnerability", "where is the other side weak".
---

# Hunter-seeker

## What the advice is for

1. Say what is in front of you: a scenario file in `wargames/`, a historical case, or a published account. If it is none of these, stop. This method advises a side in a game and reads the past. It plans nothing real.
2. The side advised, the side opposed, and the objective of each as the scenario or the account states them. The turn, or the date.

## The other side holds itself up by something

1. Center of gravity: what the other side's effort depends on, as the text gives it. A force, a backer, a supply route, an ally's agreement, a leader's standing. Name it from the text, not from a guess.
2. Critical vulnerability: where that thing can be reached, as the text allows. The assumptions it rests on: that a route stays open, that an ally stays willing, that a number holds.
3. For each assumption, the indicator that would show it weakening: something the scenario or the account could observe, written as a sentence.
4. How such a point has been pressed before, in published history. What happened, with the source and its date.

## Lines of approach, ranked

1. Three at most. For each: the move, what it presses on, what it needs, what it risks, and the first thing that would show it is wrong.
2. Rank them by how little they depend on an assumption the indicators cannot see.
3. Say what would make you drop the first choice.
4. The second-order effects of a move: who else is watching, what an ally reads into it, what the move costs the side that makes it.

## Tables

- An order of battle or a score sheet in the workspace: `xlsx_read` for a range of a spreadsheet, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.
- A country's spending beside its economy: `country_profile` for military expenditure in current dollars and as a share of GDP, and GDP, six years, each value with its year. The series lag; say the year with the figure.

## Sources and citations

- `read_file` and `pdf_read` for the scenario and the account, `web_fetch` for a history on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- It advises a side in a scenario, a historical case or a published account, and names no real person, unit, place or time as a target. It plans no real operation and helps target no one. Nothing here designs or improves a weapon.

## Report

- The center of gravity and the vulnerability in one line each, with the place in the text each comes from.
- The assumptions, each with its indicator.
- The lines of approach, ranked, each with what would prove it wrong.
- What you could not see from what you were given.
