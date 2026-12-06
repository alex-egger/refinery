---
name: hardware-design
description: A product's design and its electrical engineering. Load for "schematic", "datasheet", "BOM", "power budget", "tolerance stack", "worst case", "should I use", "DFM", "part choice".
---

# Hardware and product design

## What it has to do

- The requirement in numbers before anything is chosen: the input range, the load, the environment (temperature, humidity, vibration, ingress), the lifetime, the volume, the cost target, and the standards it will be held to.
- What is fixed and what is open. A connector, a supplier or a certification the user already has is a constraint, not a variable.

## Budgets before parts

- Power first: every rail's worst-case draw, the converter's losses, the thermal path, and a battery's usable capacity after age and temperature.
- The error budget second. For a measurement, each term's contribution (the reference, a resistor's tolerance, an amplifier's offset, noise, drift over temperature), and the total at the worst corner.
- Then the trade study. Name the criteria and their weights before the candidates, or the study only justifies a choice already made.

## Reading a datasheet

- `pdf_read` for the datasheet itself. A typical figure is not a guarantee: use the minimum and maximum columns, and read the conditions in the notes and on the typical-characteristic curves.
- `datasheet_lookup` finds a part's datasheet by its number and reads page 1: the description, the features, often the pinout and the orderable part numbers. It keeps the whole datasheet as a source, and `source_open` reads a later page of it.
- `image_read` looks at a picture in the workspace — a photo of a board, a scan of a schematic — and answers a question about it. On a provider it spends one call of the session's model, and what it says is a model's reading, which can be wrong: a pin it names is checked against the datasheet.
- A footnote can void the headline: "up to", "at 25 °C", "with adequate cooling", "subject to change".
- Check the revision history and the errata. A part with a silicon revision has a list of things that do not work on the earlier one.

## Electrical engineering

- Resistors: the tolerance, the temperature coefficient, the voltage coefficient for a high-value part in a high-impedance node, and the pulse and power rating with its derating.
- Capacitors: the effective capacitance under DC bias for a ceramic, the equivalent series resistance against ripple current for an electrolytic, lifetime against temperature, and voltage derating.
- Worst-case design puts every parameter at its worst legitimate value at the same time. A root-sum-square estimate needs tolerances that are independent and Gaussian; say which one you used.
- Protection: reverse polarity, overcurrent, ESD at every connector, inrush, a shorted output, a lost ground, and whatever the user can plug in wrongly.
- Return currents: where the current actually goes, the impedance a noisy return shares with a quiet one, and decoupling at the pin that needs it.
- Signal integrity, when the edge is fast against the length: when a trace stops being a wire, the impedance it should have, and what has to be matched.
- Interference is designed in: loop areas, slew rates, filtering where a cable enters, and a ground plane that is not carved up.

## Product design

- One row of the bill of materials is one part. `csv_profile` on it first, then one whole script, run once, for the cost at volume, the lines with a single source, and the parts going end-of-life. The command waits for the user's approval.
- Design for the process that will make it: tolerances the process can hold, a datum scheme, draft, wall thickness, radii, fasteners or snaps, and an assembly order with no reorientation.
- The test strategy with the design: what is checked in circuit, what at functional test, and the fixture each needs.
- A second source named for every part that would stop the line.

## Rules

- Safety is named, not assumed. Mains, a battery charger, a medical device, a vehicle, or anything a failure could hurt someone: name the standard that applies (IEC 62368-1, IEC 62133, UL 60335, IEC 60601, ISO 26262) and say that a licensed engineer has to sign the design off.
- Nothing here is a certified design, and nothing here designs or improves a weapon.
- Say what you assumed. A number with no condition behind it is a guess.

## Report

- Lead with the decision and what it trades: cost against margin, size against efficiency, time against risk.
- Every figure with its source: the datasheet page, the clause of the standard, the file and column.
- The worst case, not the typical.
- What was not checked, and the part of the design that is still an open question.
- A source a tool kept is cited by its number, `[S12]`; one that is only named, by its document and date.
