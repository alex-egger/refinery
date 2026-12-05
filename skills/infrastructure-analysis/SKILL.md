---
name: infrastructure-analysis
description: A piece of critical infrastructure as its regulators and operators publish it: who owns it, its capacity and conditions, what it depends on, and the rules it answers to. Load for "critical infrastructure", "the grid", "pipeline", "port capacity", "who owns", "NERC CIP".
---

# Critical infrastructure analysis

## Name the asset

1. What it is, in the terms its regulator uses: a generating unit, a transmission line, an interstate pipeline, a port terminal, a rail subdivision, a refinery, a data centre. One asset's figures are not a system's.
2. Who owns it, who operates it and who regulates it, from the filing or the register that says so. A parent company and the operating subsidiary are two names.
3. Where it is, as the publication places it. A map is a source: name it and its date.

## Capacity, with its conditions

1. Nameplate, design throughput and what was actually moved or generated in a stated period are three numbers. Give each with its period and its source.
2. A peak is a peak on a day. A capacity factor is an average over a year. Say which a figure is.
3. Utilisation as arithmetic: throughput against capacity, the period named.

## What it depends on

1. The inputs, as the operator and the regulator publish them: fuel, water, power, a rail line, a road, a telecom link, a workforce. One lost input can stop an asset that is otherwise whole.
2. Redundancy as the regulator requires it and as the operator reports it: the criterion a publication names, the lead time for a spare that an operator states.
3. Interdependence one direction at a time: what this asset needs, then what needs it. Keep each claim with its source.

## The rules it answers to

1. The standards and the filings by name, number and version: a reliability standard, a security directive, a permit, a rate case.
2. A compliance status is what a filing says on a date. It is not a measure of the asset.

## Tables and names

- A capacity table, an outage log or a register of owners: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.
- An owner or an operator with a name from elsewhere: `sanctions_check` screens it, and its answer says which lists it read.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- `web_search` finds the register and the filing.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- It plans no real operation and helps target no one. Nothing here ranks an asset as a target, names a way to bring a specific facility down, or works out what a loss would cause at a named place.
- A security posture is not in public documents. A question that needs one is refused: say so and call `escalate_blocker(summary, details)`.

## Report

- One claim per line, and its source and date next to it.
- Every capacity with its period and its conditions.
- Separate what the filing says from what you infer from it.
- Say what could not be found in public sources.
