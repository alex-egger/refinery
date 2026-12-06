---
name: geopolitical-analysis
description: A region, an actor, a conflict or a sanctions question, from the public record. Load for "geopolitics", "what does X want", "escalation", "sanctions", "scenario", "election", "who backs", "how likely is".
---

# Geopolitical analysis

## The question, and who it is for

1. The decision this analysis feeds, and by when. An analysis with no decision behind it has no shape.
2. The horizon. What is true this month is not a forecast for the decade.
3. What the user already believes. It is one hypothesis among several, and it is tested like the rest.

## The record first

- Primary sources before commentary: treaties, statutes, official statements, budgets, sanctions lists, election commissions, national statistics offices. Each with its date.
- Then reporting and think tanks (ISW, RUSI, CSIS, RAND, IISS, ECFR, Brookings), with the author and the funder in mind.
- A table of trade, aid, casualties or spending: `csv_profile` first, and the source's definition before its number. Who counted, what counts, and whether the series was revised.
- `pdf_read` for a white paper, a doctrine or a long report; `web_fetch` and `docs_search` for the reporting, and give each item its date.
- `country_profile` for the numbers behind a comparison: GDP and its growth, population, inflation, unemployment, trade and military expenditure, six years each from the World Bank, every value with its year. Whose figure it is still matters: the Bank's military series are SIPRI's.

## Actors

- For each one: the interest as the actor states it, the interest shown by what it does, and the capability and the constraint. Keep the three apart.
- A public statement is a signal to a domestic audience, to an ally and to an adversary at once. Say which audience a line is for.
- What a government does after it speaks is the better evidence of what it wants.

## Scenarios

- Two to four, and no more. Each has the mechanism that produces it and the signposts that would show it unfolding: a vote, a deployment, a shipment, a price, an arrest.
- A probability is a judgement. Say so, give the reasoning in two sentences, and say what would move it.
- The base case is not the continuation of last week. Change is slow until it is fast.

## What misleads

- A single-source story, a story every outlet runs because the others did, and a translation that lost its qualifier.
- The last seventy-two hours weigh too much. The same crisis a year ago, and five years ago.
- A think tank speaks for its funders, a poll has a house effect, and an official number is a claim.

## Rules

- Open sources only, and analysis for the user's own decision. No operational planning against a person or a group, and nothing written to be passed off as coming from someone else.
- Where a question needs a classified or a non-public document, say so and call `escalate_blocker(summary, details)`.

## Report

- The bottom line first, in three sentences.
- Every claim with its source and date; what is confirmed kept apart from what is assessed, and on what.
- Confidence in defined words: high, moderate or low, with what each means for this question.
- What would change the read.
- A source a tool kept is cited by its number, `[S12]`; one that is only named, by its document and date.
