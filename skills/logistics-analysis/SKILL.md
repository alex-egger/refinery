---
name: logistics-analysis
description: Lift, throughput and days of supply from published rates, the industrial base through public awards, routes and ports, and inventory arithmetic over workspace data. Load for "supply chain", "throughput", "strategic lift", "days of supply", "port capacity", "supplier", "lead time".
---

# Logistics analysis

## Say what moves, from where, for how long

1. The force or the plant to be sustained, the distance, the time. Each changes the arithmetic.
2. The published rates: consumption per unit per day, a ship's or an aircraft's capacity and cycle time, a port's or a railhead's throughput. Each with its source, date and conditions.

## The arithmetic

1. Lift: the mass to move against lift per cycle, and the fleet to do it. The published figures, the calculation shown.
2. Throughput: a route's narrowest link. A port's berth capacity or a road's daily tonnage as published. The constraint, named.
3. Days of supply: stock against consumption, by class, with the assumption that drives it.
4. Over the workspace's own data: `csv_profile` for a CSV of inventory, shipments or lead times, `xlsx_read` for a range of a spreadsheet, then one whole script run once. The command waits for the user's approval.

## Routes

1. Ports, chokepoints and routes from published sources, with the distances.
2. A closure or a hazard as the notice states it: who issued it, when, what it covers.
3. A merchant vessel the user names, by its MMSI: `ship_track` for where it was when it last broadcast, with the feed named in the answer. It is what receivers heard, not a complete picture.

## The industrial base

1. Who supplies what: awards as the public record shows them, by supplier and, where the record says, by plant. `contract_lookup` for the awards by supplier, agency or industry code, `web_fetch` for the announcements, and a citation for each.
2. Time to replenish: a production rate as the company or the service states it, and the lead time of a long-lead item as published.
3. A supplier's sanctions exposure is a lookup with a date. Say when it was checked and against which list.
4. A solicitation open now: `sam_lookup` for the opportunities posted in a window, by words of a title, a product or service code, a NAICS code or a state, and for a supplier's registration and any exclusion recorded against it. It needs the `sam_gov` key in the configuration, whose calls are counted at eight a day here; an answer is served again from the file for a day. An exclusion found is a fact with its dates; none found is not a clearance.

## Tables

- An inventory, a shipment log or a list of awards: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.
- A country's spending beside its economy: `country_profile` for military expenditure in current dollars and as a share of GDP, and GDP, six years, each value with its year. The series lag; say the year with the figure.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- It plans no real operation and helps target no one: it describes a logistics network, and it places no unit and none of a unit's shipments; where a merchant vessel said it was is the vessel's own broadcast. Nothing here designs or improves a weapon.

## Report

- One claim per line, and its source and date next to it.
- Each result of arithmetic with its inputs, so a reader can redo it.
- The constraint of any route or chain you analyse, named.
- Say what could not be found in public sources.
