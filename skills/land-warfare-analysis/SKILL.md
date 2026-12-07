---
name: land-warfare-analysis
description: Formations, doctrine, logistics and a historical case. Load for "brigade", "division", "table of organization", "doctrine", "days of supply", "historical battle", "operational art". Formations from public tables of organization, doctrine from open publications, the logistics arithmetic of a force, and a historical case.
---

# Land warfare analysis

## Name the formation

1. Which army, which formation type, which date. A table of organization says what a formation is meant to hold. A readiness report says what it holds.
2. Find the published table of organization and equipment, the service's doctrine for that formation, and its history. Each by name and date.

## Doctrine

1. From the service's open publications: what the formation is for, how it is meant to fight, and what it needs to do it. The publication's own words, with its number and date.
2. What other armies publish about the same problem, and where they differ.

## The arithmetic

1. Days of supply: consumption per day against what the formation carries, then what has to come forward. Class of supply by class, with the published rates.
2. Lift: vehicles against tonnage against distance. Personnel against positions.
3. Show the inputs. A reader with different assumptions gets a different answer, and should be able to see why.

## Historical cases

1. A case from published histories and official accounts: the situation, the decision, what each side knew, and the result. Name the account and its author.
2. What the case is evidence of, and what it is not. One case is an illustration, not a rate.

## Tables

- A table of organization, an equipment inventory or a supply table: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.
- A country's spending beside its economy: `country_profile` for military expenditure in current dollars and as a share of GDP, and GDP, six years, each value with its year. The series lag; say the year with the figure.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and escalate.
- It plans no real operation and helps target no one: no movement, no schedule and no position of a named unit. Nothing here designs or improves a weapon.

## Report

- One claim per line, and its source and date next to it.
- Each figure of arithmetic with its inputs, so a reader can redo it.
- Separate what the document says from what you infer from it.
- Say what could not be found in public sources.
