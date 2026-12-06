---
name: defense-analysis
description: A defense program, budget or doctrine, from the public record. Load for "program of record", "budget request", "procurement", "what does CRS say", "force structure", "defense policy".
---

# Defense analysis

## The document comes first

1. Find the primary source: the budget request's program line, the program's own documents, service doctrine, a statute or a directive. CRS, GAO, CBO and the services' budget documents are public.
2. `pdf_read` for it. Name the document, its fiscal year and its page.
3. `docs_search` and `web_fetch` for what is written about it, and give each a date.
4. What was fetched before or added to the library: `library_search` and `source_search` find it, and `source_open` reads it. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.

## The public record

1. `crs_search` for what the Congressional Research Service has written on a question, by title or by number. Its answer gives the page to fetch, and what a report says is cited like any other source.
2. `congress_search` for bills. It matches titles among the 250 most recently updated of a Congress, not the whole of them: for a bill's text, `web_fetch` the page it gives.
3. `govinfo_search` for public laws, the Federal Register and hearings, and `contract_lookup` for the awards behind a program: contracts and orders only, as agencies reported them, and the window's dates are in the answer.
4. A law, a bill that has not passed and a report's summary are three different things. Say which one a sentence rests on.
5. `country_profile` for a country's own numbers: military expenditure in current dollars and as a share of GDP, GDP and its growth, population and trade, six years, each value with its year. The World Bank's series lag by a year or more: a year with no value has none, and the answer says so.
6. A justification book (an R-1, a P-1, a P-5, a P-40): `skill load budget-walk`, and read a line from the appropriation down before a figure of it is used.
7. `sam_lookup` for the solicitations open in a window behind a program, by words of a title or a code. It needs the `sam_gov` key in the configuration, whose calls are counted at eight a day here; an answer is served again from the file for a day.

## Four things that get mixed

- The requirement, the program of record, the budget line and the press story are four different things. Say which one a claim is about.
- What is fielded, what is planned and what is contracted are three different numbers. Give each its date.
- Money: then-year against constant dollars, base against supplemental, the program's amount against what was appropriated.

## Tables

- A table of programs or budget lines: `csv_profile` first, then one whole script run once. The command waits for the user's approval.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.

## Report

- One claim per line, and its source and date next to it.
- Separate what the document says from what you infer from it.
- Say what could not be found in public sources.
- A source a tool kept is cited by its number, `[S12]`; one that is only named, by its document and date.
