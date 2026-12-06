---
name: production-analysis
description: A line's production data: throughput, yield, OEE, downtime, unit cost. Load for "OEE", "first pass yield", "takt", "Cpk", "scrap rate", "why is the line down".
---

# Manufacturing and industrial production

## What one row is

- `csv_profile` on every file. State what one row is (a unit, a machine-hour, a shift, a work order), the time zone and the unit of measure.
- Good units against units started, planned against unplanned downtime. These pairs get mixed; say which one a number is.

## The numbers a plant runs on

- Throughput is units per hour. Takt time is demand over available time; cycle time is how long one unit takes. Say which, and over what window.
- First-pass yield counts what was right the first time. Rolled throughput yield multiplies the steps, and is always the lower. Name the steps.
- OEE is availability × performance × quality. Give the three parts, and the ideal cycle time the performance part assumes.
- Capability (Cpk) needs a stable process and a measurement system that can see the spread. Report the sample size, and do not report capability on a process that is drifting.

## Losses and cost

- A Pareto of downtime causes, by time and not by count. Say whether the cause codes can be trusted.
- Unit cost is materials, labor and overhead over good units, not over units started. Name the overhead rate and where it came from.

## One whole script, run once

- Profile first, then write one script and run it once. The command waits for the user's approval.

## Rules

- A number without its unit, its window and what one row is has not been reported yet.
- A bad shift, a missing shift or a drifting process is not smoothed into an average.
- Where the data cannot answer the question, say so and escalate.

## Report

- Lead with the constraint and what it costs, in units and in money.
- Give every number its file, column and filter, with its unit.
- Say what the data cannot tell you: the measurement system, the missing shift, the cause code nobody uses.
