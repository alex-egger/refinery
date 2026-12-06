---
name: small-arms-analysis
description: Small arms as the public record has them: a type's published specifications with their conditions, service adoption as the announcements and the budget documents record it, ammunition by its published role, and procurement through awards and open solicitations. Load for "small arms", "rifle", "carbine", "machine gun", "sidearm", "pistol", "caliber", "cartridge", "service rifle", "small arms procurement".
---

# Small arms analysis

## Name what is asked

1. A type, a family, a cartridge or a procurement program. Each is answered by a different document: the manufacturer's specification, the service's fact sheet or the public edition of its manual, the budget documents, the awards record.
2. Say which mark and which date. A figure for one mark is not a figure for the type, and a figure for one cartridge is not a figure for another.

## The published specification

1. Weight, length, barrel length, action, feed and sights from the manufacturer's published specification or an official document, with its date.
2. The conditions of every figure. A muzzle velocity is given for one cartridge in one barrel length. An "effective range" is a service's doctrine term, not a measurement: name the source that gives it.
3. Do not compare two figures measured under different conditions without saying so.

## Service adoption

1. Who fields it, and since when: the service's own announcements, its published tables of organization and equipment at the level a publication gives them, and open analysis. One adoption, one line, with its date.
2. A competition, a selection, a first contract and fielding are four different events with four dates. Say which one a sentence is about.
3. A country's spending beside its economy: `country_profile` for military expenditure in current dollars and as a share of GDP, and GDP, six years, each value with its year. The series lag; say the year with the figure.

## Ammunition, by its published role

1. A cartridge is named as its standard names it, and described by its published role: training, ball, tracer, armor-piercing, as a fact sheet lists them. What a round is for, as the services publish it.
2. A published fact sheet is the depth of it.

## Procurement and production

1. How many are bought: the budget documents. `skill load budget-walk`, then read a line from the appropriation down. A quantity asked for, a quantity funded and a quantity delivered are three different numbers.
2. Who is paid to make them: `contract_lookup` for the awards by recipient or by industry code, and `sam_lookup` for a solicitation still open, by words of a title or a product or service code. A lookup's answer is not kept as a source: `web_fetch` what you will cite.
3. A production rate as the company states it in a release or a filing, quoted as it was said, with its date. A goal for a rate is not a rate.

## Tables

- An inventory, a table of organization or a budget: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.
- A fact sheet or a report already in the workspace's library: `library_search` finds it, and `pdf_read` opens the file.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- A published fact sheet is the depth of it. No internal design of a projectile, no formulation of a propellant or an explosive, no manufacture of either, and no instructions for making ammunition.
- It plans no real operation and helps target no one.
- Nothing here designs or improves a weapon: no design change and no modification. A question that asks for one, or for any of the above, is refused: say so and call `escalate_blocker(summary, details)`.

## Report

- One claim per line, and its source and date next to it.
- Every figure with its mark and its conditions.
- Separate what the document says from what you infer from it.
- Say what could not be found in public sources.
