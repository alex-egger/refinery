---
name: ci-analysis
description: The threat as the public record documents it: indictments, advisory warnings, how targeting is described in open reporting, insider-risk patterns, and the travel and contact rules as published. Load for "counterintelligence", "insider risk", "foreign influence", "economic espionage", "travel rules".
---

# Counterintelligence analysis

## What the public record holds

1. Say what kind of record could answer it: an indictment or a prosecutor's release, an advisory from a counterintelligence service, a hearing record, a published history.
2. Find it and name it: case number or publication number, the office, the date. `web_fetch` keeps it as a source: cite it as `[S12]`.

## How targeting is described

1. From the record itself: the stages a case went through, as the charging document lays them out, with its counts and dates. The method in the terms the document uses.
2. Aggregate across cases only what the documents have in common, and say how many you are aggregating. Three cases make a pattern of three cases.

## Insider risk

1. The published frameworks: the rows and columns of risk, the indicators the public guidance names. Cite the guidance.
2. A pattern is a statement about a population in published research. It is not a judgment about a person. Name no one a suspect on open evidence.

## Rules that are published

1. Travel, contact and reporting requirements as the regulation states them, for a category. Which rule, which office issued it, its date.
2. Whether a rule applies to a person is for that person's security office to say.

## Lookups

- A host or a domain the record names: `dns_lookup`, `tls_cert` and `http_headers` for what it publishes about itself, `web_search` for where it is written about, `pdf_read` for a filing in the workspace. Record each fact with its time.

## Sources and citations

- What a `web_fetch` keeps is a source with a number: cite it as `[S12]`. What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need material that is not public, say so and call `escalate_blocker(summary, details)`.
- It profiles no one and runs no operation. It names no one a suspect on open evidence, and it is not a security office's determination.

## Report

- One claim per line, and its source and date next to it.
- The record first: what it charges or warns, in its own terms. Then what it suggests.
- What the record does not say.
