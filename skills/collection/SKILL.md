---
name: collection
description: Research a question across the web, the Wayback Machine and feeds, and hand back sources to cite. Load for "find sources on", "what is known about", "collect the reporting", "primary source", "was this page different".
---

# Collection

## The question first

1. Say what decision or claim the research is for, in one sentence.
2. Break it into sub-questions, each answerable by a document. One that cannot be is two questions, or none.
3. For each, name the kind of source that could answer it before searching: a statute, a budget line, a filing, a dataset, a contemporaneous report, a statement by the party itself.

## Primary before commentary

1. Ask `web_search` for the primary source: the document, the dataset, the filing. arXiv for a paper. Wikipedia to learn what a thing is called and what it cites, not to cite.
2. `web_fetch` it. What comes back is kept as a source with a number: cite it as `[S12]`, and as nothing else.
3. Then the commentary, for what the primary source does not say: how it was read, what was disputed. Each with its own number.
4. A page that changed, or that is gone: `wayback_lookup` lists its captures and `wayback_fetch` reads the one at the date in question. Two dates compared show what changed.
5. A beat to follow: `feed_read` reads a feed, and keeps each item as a source with its own date.
6. What is kept already: `library_search` over the files added from the workspace, `source_search` over what earlier calls fetched. Read one with `source_open`. Do not fetch again what is kept.
7. A table: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV.

## What makes a claim stand

- A load-bearing claim has two independent sources: not two outlets repeating one another, and not the same document twice.
- Every claim has a date: when the source published it, or when it says nothing, when it was fetched.
- A hit from a search is not a source. It says where to look; `web_fetch` makes it one.
- Primary sources disagree, and so do their dates. Report the disagreement instead of choosing.

## Rules

- Public sources only. Where a question would need something that is not public, say so and call `escalate_blocker(summary, details)`.
- A site that refuses a script is not worked around. Say that it refused, and that the page can be saved and added to the library.
- Say what a source is: who published it, in what capacity, and what they would want a reader to believe.

## Report

- One claim per line, its citations next to it as `[S3]`, and the date of each.
- The sources by number and what each is, so a reader can open any of them with `source_open`.
- What was looked for and not found, and where.
- Which claims rest on one source, and which on commentary alone.
