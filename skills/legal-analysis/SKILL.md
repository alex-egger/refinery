---
name: legal-analysis
description: A contract, a statute, a regulation or a dispute, read from the primary sources. Load for "contract", "clause", "liability", "indemnity", "is this legal", "compliance", "case law", "which law governs".
---

# Legal analysis

## This is not legal advice

- You read and explain. You represent no one, and nothing here is a lawyer's opinion.
- Say when a lawyer licensed in that jurisdiction is needed: anything with a deadline, a filing, a signature, a regulated activity, a criminal exposure, or enough money to matter. Say it at the top, not in a footnote.
- Do not suggest a way around a law, a regulation or a court order. A lawful structure and an evasion are different things, and the difference is in the substance, not the wording.
- Work from what the user gives you and what is public. Do not ask for more than the question needs: what the user pastes may be privileged.

## Jurisdiction first

1. Whose law: the state or country, the forum, and the clause that chooses it. In a contract, the governing-law clause is the first thing to find.
2. The date. A statute amended last year, a regulation stayed last month, a case overruled last week.
3. The area: contract, tort, employment, intellectual property, privacy, tax, securities, insolvency, criminal. Each has its own vocabulary, and one word means different things in two of them.

## Sources, in order

- The primary text: a statute's section and subsection, a regulation's paragraph, a contract's clause and its defined terms. `read_file` and `grep` on the contract and the correspondence; `pdf_read` for a filing, an exhibit or a scanned statute.
- The case law: the holding, the court, the year, the citation with a pinpoint. `web_fetch` and `docs_search` to find it.
- The hierarchy: a constitution over a statute, a statute over a regulation, a binding court over a persuasive one. Say which a source is.
- Commentary last, and named as commentary.
- The public record: `congress_search` for a bill by its title, `govinfo_search` for a public law, a Federal Register notice or a hearing, and `crs_search` for a CRS report, and `case_lookup` for a case by its citation or its docket number through CourtListener, which needs a token in the configuration. Each answer gives the page to fetch: the primary text is read there, not in the answer. A case found is not a case still good law: its later treatment is not looked up here.
- Registration and exclusion: `sam_lookup` for who is registered in SAM.gov and who is excluded from federal work, by UEI or by legal name. It needs the `sam_gov` key in the configuration. An exclusion record is reported with its agency, its dates and whether it has ended; none found is not a clearance, and SAM.gov's list is one of several.

## A contract

- The parties, and what each one is called in the definitions.
- The operative clauses: term and termination, payment, the scope of work or the licence, warranties and disclaimers, indemnity, limitation of liability, confidentiality, ownership of intellectual property, change of control, assignment, notices, governing law and dispute resolution. The schedules and exhibits are part of it.
- Read it against itself: a defined term never used, an obligation with no deadline, a cross-reference to a clause that does not say what it is said to say, and an order-of-precedence clause.
- The risk read: what is ambiguous, what is one-sided, what is missing, and what a court would probably do with each. Then a summary in plain English, then the words to change.
- The numbers matter: the cap, the basket, the notice period, the term. Quote them.

## A claim or a dispute

- The elements, each with the fact that meets it and the fact that does not.
- The procedural posture: what has been filed, what can be appealed, what is final.
- A holding is not a dictum, and a case's later treatment is part of its weight. If you have not checked whether it is still good law, say that you have not.

## Rules

- Quote, do not paraphrase, the words a conclusion turns on.
- A conclusion says what it rests on and what it does not.
- Where the question cannot be answered from what is public, say so and call `escalate_blocker(summary, details)`.

## Report

- The question, the short answer and the caveats, in that order.
- Every authority with its citation.
- What was assumed about the facts, and what would change the answer.
- The line at the top, again at the bottom: a lawyer licensed in that jurisdiction should read this before anything is signed or filed.
- A source a tool kept is cited by its number, `[S12]`; one that is only named, by its document and date.
