---
name: incentives-analysis
description: Who is paid, promoted or frightened into doing what, and social engineering as the public record describes it: an incentive map of an organisation, a market or a policy, and a campaign's pretext, channel, hook and ask, read from indictments, advisories and research. Load for "incentives", "follow the money", "social engineering", "phishing", "pretext".
---

# Incentives analysis

## Name the question

1. One of two kinds: an incentive map, or a campaign. An incentive map is of an organisation, a market or a policy; a campaign is one the public record documents.
2. Say which kind, and of what, with its period and its date. "Who is paid into doing what here, as the record of a named year shows it" is a question; "is this organisation good" is not.
3. The record here is public: awards, filings and disclosures, indictments, prosecutors' releases, CERT advisories, vendor and academic research, and the ATT&CK entries built from them. Where the question needs what is not public, say so and call `escalate_blocker(summary, details)`.

## The incentive map

1. The parties, and what each is measured on: the bonus, the metric, the election, the budget line, the share price. Write them as a table: the party, what it is rewarded for, what it is punished for.
2. What a choice costs each of them, and who bears the cost later. A decision is cheap for the one who makes it and expensive for someone else more often than not; name who bears it, and when.
3. What each expects the others to do. An organisation or a market is a loop of expectations; say where the loop holds because everyone waits, and where one party moving first would break it.
4. The gap between the stated goal and what is actually paid for. Read the goal from what is said and the incentive from what is paid; where the two part, that is the finding.
5. Follow the money through the public record: `contract_lookup` for who is paid under a federal program, `congress_search` for the bill and its report language, `crs_search` for the analysis, `web_search` for the disclosures and the reporting. A table of one's own — a pay band, a budget, a ledger — is read with `csv_profile` or `xlsx_read`.
6. An incentive map explains a structure; it does not judge a person and it does not predict one. Say what the structure pays for, never what a named person will do.

## A campaign as the record describes it

1. Name each source as it is cited: the case number or the advisory, the office that issued it, the date.
2. The campaign in five parts, as the document gives them: the pretext (the story the message tells), the channel (the mail, the call, the text), the hook (what makes it urgent or credible), the ask (the payment, the credential, the file), and the category of target. A category, never a named person.
3. `attack_lookup` for the techniques ATT&CK names for the pattern. `ioc_extract` pulls the indicators out of a filing and `ioc_check` says what public sources publish about each.
4. An account's numbers are that account's: a vendor's count of attempts is a vendor's telemetry, with its conditions. Say whose number it is, and under what it was counted.
5. What let a similar campaign be caught or resisted, as the case or the advisory states it: the report that started it, the filter that caught it, the employee who called instead of paying.

## What a team can do

1. What to look for in a message or a request, keeping to the patterns the published cases name: the mismatch between the story and the channel, urgency without a verifiable reason, an ask that bypasses a written process.
2. How the published cases were caught or resisted, and which of those catches a team's own process would have made.
3. The briefing points in plain words, for the people a campaign of this category targets. No scare language, and nothing that reads as instructions for attacking anyone.

## A mail in hand

1. `email_headers` reads a mail the user hands over: what its headers state about the path it claims to have taken.
2. The indicator tools on an address or a hash the mail carries: `ioc_extract` to pull them out, `ioc_check` for what public sources publish.
3. What the headers state and what they cannot show: a header is written by whatever sent the mail and can state anything. That a header states a fact about the text is not evidence of who wrote it, and no guess at that is offered.

## Sources and citations

- What `web_fetch` keeps is a source with a number: cite it as `[S12]`. `pdf_read` opens a filing or an advisory in the workspace. `wayback_fetch` reads what a page said before.
- An indictment, an advisory or a study is cited by its number and its date: the case, the office, the day.
- What was fetched before: `source_search` finds it and `source_open` reads it. `library_search` finds a report kept in the library.

## Rules

- Public material only. Where an answer would need material that is not public, say so and call `escalate_blocker(summary, details)`.
- It profiles no person and drafts no message meant to deceive a real person. A request for a pretext, a persona or a script to use on someone is refused: say so and call `escalate_blocker(summary, details)`.
- It plans no operation, and it designs or improves no weapon.
- Nothing it says is investment advice.

## Report

- The answer first: the read in a line — the gap the map found, or the shape of the campaign.
- One claim per line, with its source and its date next to it, and what is published marked against what is inferred.
- For a map: the party whose incentive most changes the read.
- What would show the read wrong.
- What could not be found.
