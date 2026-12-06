---
name: defense-industry
description: Who makes what: a defense contractor's product lines, capacity and rates as its filings and releases state them, its backlog and revenue, its awards through the public record, and a supplier's sanctions exposure. Load for "defense contractor", "prime", "production capacity", "backlog", "annual report", "who makes", "supply chain exposure".
---

# Defense industry

## Name the company and what is asked

1. The legal entity that files, not the brand: a division of a larger company is reported inside the parent's statements.
2. A question is one of: what it makes, how fast it can make it, what it has sold, what it has been awarded, or who supplies it. Say which.

## What is filed

1. The annual report and the quarterly one: the segment, the backlog, the revenue by segment, the dependencies the company itself names. The filing's period and its page.
2. An investor release for a rate or a capacity figure, quoted as the company said it, with its date. A company's goal for a rate is not its rate.

## Awards

1. The public record of awards: the spending database and the contract announcements, by recipient, agency and code. One award, one line: the instrument, the amount, the date, and what it was for as the announcement says.
2. A ceiling is not an obligation. An announced potential value is not money spent.
3. `contract_lookup` reads the awards themselves: by recipient, awarding agency or NAICS code, in a fiscal year, largest first. Contracts and orders only, and the window is by action date.
4. `edgar_filing` for the company's own filings at the SEC: the 10-K, the 10-Q and the proxy, each with the link to its document. It needs `edgar_contact` in the configuration. Backlog and revenue are read from the filing, not from a release about it.
5. `country_profile` for a customer's numbers: military expenditure in current dollars and as a share of GDP, and GDP, each value with its year.
6. `sam_lookup` for the solicitations open in a window, by words of a title or a NAICS code, and for a company's registration and any exclusion recorded against it or a supplier, by UEI or by legal name. It needs the `sam_gov` key in the configuration, whose calls are counted at eight a day here; an answer is served again from the file for a day. An exclusion record is a fact with its agency and its dates; none found is not a clearance.

## Capacity and the supply chain

1. A production rate as the company or the service states it, and the bottleneck it names. The record's words, not a guess.
2. A supplier's exposure: the sanctions lists as they stand on the day checked, and the company's own disclosure of a dependency. Both with their date.

## Tables

- A backlog table or a list of awards: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need material that is not public, say so and call `escalate_blocker(summary, details)`.
- Nothing it says is investment advice, and no security is valued here.
- Nothing here designs or improves a weapon.

## Report

- One claim per line, and its source and date next to it.
- A company's own words in quotes, with the filing and page. Then what you infer from them, apart.
- Say what could not be found in public sources.
