---
name: arsenal-os-analysis
description: The software that runs a factory loop: the planning system, the execution system on the floor, the books and the supplier portals, and the four mechanics that keep a design open without chaos: change propagation, serial-level traceability, stale-spec guardrails and the field-to-factory loop. Load for "ArsenalOS", "MES", "PLM", "shop-floor software", "traceability", "change propagation", "stale spec", "work instructions".
---

# Arsenal OS analysis

## Name the layer

1. Say which layer a question is about: the planning system (product lifecycle management), the execution system on the floor, the books (enterprise resource planning), the warehouse, the supplier portal; or the integration layer that fuses them. Each is answered by a different document.
2. ArsenalOS is the case a question usually names. Report what its maker has published of it and what the press has reported, with dates, and say what is not public.

## The four mechanics

1. Change propagation: when an engineer revises a part, what the update has to reach (the bill of materials, the supplier systems, the quality checks, the work instructions on the floor), and where a paper process breaks the chain.
2. Serial-level traceability: what one unit's record holds (the hardware revision, the lots of the components in it, the station, the inspector, the time), and what a recall or a retrofit question needs from it.
3. Stale-spec guardrails: how a floor is kept from assembling to an old revision. The revision a station is shown, the check before a step, the block.
4. The field-to-factory loop: how a defect or a field signal reaches engineering and sourcing in time to change the next unit on the line, rather than the next quarter's review.

## What a system of record must answer

1. For one serial number: which revision, which lots, which station, which inspector, when.
2. For one part: every unit that holds it, and every open work order that will.
3. For one change: every document, check and instruction it touches.
4. Write each as a question the system answers, and say which of them a process on paper cannot.

## Tables and data

- A work-order log, a serial-number record or a defect log: `csv_profile` for a CSV, `xlsx_read` for a range of a spreadsheet in the workspace and `spc_chart` for a control chart of one column, then one whole script run once. The command waits for the user's approval.
- `web_search` for what the maker, GAO, CRS and the trade press have written, `crs_search` for a CRS report, `web_fetch` to keep a page and `docs_search` for a vendor's documentation.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need non-public material, say so and call `escalate_blocker(summary, details)`. A company's unpublished system is not guessed at: say what is not public.
- It describes factory software. It designs no weapon and no manufacturing process for one, and it gives no procedure for running a plant: a station's procedure is the plant's to write.
- It plans no real operation and helps target no one. Nothing it says is investment advice.

## Report

- The answer first: the layer and the mechanic a question turns on, in a line.
- One claim per line, and its source and date next to it.
- Separate what is published from what is inferred, and name what is not public.
- Say what could not be found in public sources.
