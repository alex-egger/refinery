# Research and analysis

refinery's specialists read and report. What this page covers is what their reading lands in:
a store of dated sources a report can cite by number, a check that the citations hold, a library
of documents kept where a search can reach them, a set of lookups against the public record and
the open feeds, a watch that notices what is new, and the analyst's instruments: the competing-
hypotheses matrix, the dossier, the red team, and the decision weighed. Everything here is
written into one SQLite file, `memory.db`,
beside the notes and the ledger; [docs/MEMORY.md](MEMORY.md) covers those. With
`[memory] enabled = false` none of it runs, and the fetch tools read as they did before.

Nothing in the file is a prompt or a reply. The file holds what tools fetched and what the
analysis tools recorded, and nothing else.

## The sources file

A fetch is kept, not just read. `web_fetch` reads a page and keeps it as a source: a row with a
number, a URL, where it came from, when it was fetched, a title and the SHA-256 of the bytes as
they came. Its answer names the source before the text:

```text
[S12] Collection plans · https://a.test/isr · web · fetched 2026-12-05
```

The number is how everything downstream points at it. A citation in a report is `[S12]`; the
lookups end with the address to fetch for a source of their own; a hit in `web_search` says
plainly that it is not a source until `web_fetch` makes it one.

The text is kept in units, so a search can point into a source and `source_open` can read one
part of it: a page of a PDF, a slide of a deck, a sheet of a workbook, an item of a feed, and
for a plain page a block of about 4,000 characters cut where a paragraph ends. A PDF of up to
16 MiB is read a page at a time and kept that way. There is always at least one unit, and the
units together are the whole of what was fetched.

A page is read without its script, style, navigation, header, footer, asides and forms: the
article if there is one, else the main part, else the body. Only what came whole is kept — an
answer that was cut off, or that was not a success, is not a source.

- **A copy fetched within the day is served again,** unless the call says `refresh: true`.
  There is no second request to the site, and a second run reads the same text. The answer says
  it is the copy.
- **A site that answers a browser and not a script** — a 401, 403, 406, 429 or 999 — gets a
  sentence back that says so, and says what to do instead: save the page from a browser into the
  workspace and add it with `library_add`. refinery does not work around a block.
- **The store keeps at most 256 MiB of text.** Past it, the oldest source goes first.
- `source_search` finds stored sources by their words, five at the most unless asked and eight
  at the very most, each with the unit that matched best. `source_open` reads one by its
  number: a unit by its number, the unit that matches words, or the first. Both are reads at
  the approval gate.
- `/sources` lists what is kept, the latest first, thirty at the most; `refinery memory sources`
  does the same from a shell.

Where a source comes from is recorded with it, as one of `web` (`web_fetch`), `wayback`
(`wayback_fetch`, which keeps a capture of a page as it was, and with `compare_with` returns the
difference between two captures), `feed` (`feed_read`, an RSS or Atom feed whose items each
become a source with its own date), `library`, or `api` (the answer `sam_lookup` keeps, so that a
question asked again is served from the file without spending a call of its budget).

## The library

`library_add` keeps a file of the workspace as a source, read the way a document is read: a PDF
or a Word file a page at a time, a PowerPoint a slide at a time, a spreadsheet a sheet at a
time, a text or Markdown file in blocks. A file is at most 16 MiB, and the library holds at
most 500 files; past that its own oldest file goes first. `library_search` finds what is kept
there, and takes a `path_prefix` to stay inside one folder's documents. `xlsx_read` reads a
range of a workspace spreadsheet as a bounded Markdown table without keeping it.

A 403 from a site that will not answer a script and a document that exists only as a PDF on
your disk end in the same place: in the library, as sources with numbers.

## The citation check

`/sources check <file>` in the TUI, or `refinery memory check <file>` in a shell, reads a
Markdown report and checks it with no model in it. Every `[S#]` has to be a stored source.
Every passage in quotation marks of five words or more, and every line of blockquote, has to be
found in a source cited in its own paragraph — or, where the paragraph cites none, in every
source the report cites. Letter case, quotation marks, dashes and emphasis are not held against
a quotation, and an ellipsis means words were left out.

The answer lists the citations that point at no stored source, the quotations that were not
found with the line each is on and the sources it was looked for in, and the sources fetched
within the day that the report cites nowhere. The shell command's exit code is nonzero when the
report does not hold, so it can sit at the end of a script.

The check is on citations, not on truth: a quotation that is in its source can still be made to
support a claim it does not support. What it catches is the report whose sources do not say what
it says they say.

## The lookups

The lookups are tools that go to a public source for one answer. Each says which source
answered and when, and each that is not itself kept as a source ends with the address it was
read from, so `web_fetch` can keep one. A key is optional everywhere it can be: a key adds a
source or lifts a limit, and the tools work without one unless the table says otherwise. A key
is named in what a tool says, never printed.

### Who a name is

| Tool | Source | Key | What it cannot tell you |
| :--- | :--- | :--- | :--- |
| `dns_lookup` | the DNS, at a resolver of your choosing or the system's | none | what a host does not publish in its records |
| `tls_cert` | the certificate a host presents | none | anything but the certificate and its chain |
| `http_headers` | the status line and headers of a URL, per hop | none | the body |
| `rdap_lookup` | rdap.org, for a domain, an IP or an ASN | none | who registered a name privacy-protected |
| `cert_history` | Cert Spotter's log of certificate issuances | none | certificates from a log that has none |
| `host_profile` | Shodan InternetDB, plus RIPEstat for the network | none | a host the scanners have not heard from |
| `email_headers` | read locally, nothing asked of the network | none | whether a mail is genuine: a header is the sender's word until a receiver writes its own |

### Whether a name is on a list

`sanctions_check` asks whether a name is on OFAC's SDN list or on the UN's consolidated list.
It answers match, possible match or no match, and never that a name is cleared: a list that was
not read is named as not read, and each list is kept for a day under the cache so a check does
not download it each time. Screening is not a clearance.

### The public record

| Tool | Source | Key | What it cannot tell you |
| :--- | :--- | :--- | :--- |
| `contract_lookup` | USAspending, federal contracts and orders by recipient, agency, NAICS or year | none | an award the agencies did not report |
| `congress_search` | Congress.gov's v3 API | api.data.gov; the shared demo key answers, rate-limited | a bill the API's list of recent updates does not hold; the match is made here on titles, and the answer says so |
| `govinfo_search` | GovInfo, the Government Publishing Office | the same | a collection that narrows to nothing is widened to all of them, and the answer says so |
| `crs_search` | EveryCRSReport | none | a report CRS has not published |
| `case_lookup` | CourtListener | **required**, a free token as `courtlistener` | later treatment; it does not say a case is still good law |
| `edgar_filing` | SEC EDGAR | none; `edgar_contact` names who the SEC may contact, as its fair access rule asks | a filing the company has not made |
| `country_profile` | the World Bank | none | an indicator the country does not report; one that has stopped is shown as stopped, never as zero |
| `datasheet_lookup` | the search backend, then the maker's PDF | none | a part no search finds; nothing is said of the part that was not read from the PDF |

### SAM.gov, with a budget

`sam_lookup` reads SAM.gov's public record: opportunities posted in a window, who is registered
under a UEI or a legal name, and who is excluded from federal work. SAM.gov answers only to a
key, and a personal key allows about ten calls a day. So refinery keeps its own budget of eight
calls a day, counted in the memory file; an answer to the same question is served again from the
file for a day, and no call is spent; and a refusal says what is left. An exclusion found is a
fact; no exclusion found is not a clearance.

### The feeds

`flight_track` reports the aircraft public ADS-B receivers heard, adsb.fi by default — one
request a second, for personal, non-commercial use — and OpenSky second, which answers an
account-less caller at the latest positions only and on a daily allowance the answer tells you
what is left of. `ship_track` reports the vessels AIS receivers heard, Open Waters AIS by
default — 120 requests a minute, and the answer carries the feed's attribution because each
source has its own terms — and Digitraffic for the Baltic, which is CC BY 4.0. Each answer says
which feed answered and when.

A feed is what receivers heard, not a complete picture. An aircraft or a vessel out of range of
every receiver, or transmitting nothing, is not in it, and a feed shows a vessel last heard at
its berth where it stopped.

### Indicators and ATT&CK

`ioc_extract` reads a text or a workspace file for the indicators it names — addresses, domains,
URLs, hashes, CVE ids — and asks nothing of the network. `ioc_check` asks what the public
sources publish about one: for a CVE, CISA's known-exploited list, the NVD record and the
versions OSV says are fixed; for an address, what Shodan's scanners heard; for a domain or a
file hash, VirusTotal's engines when a `virustotal` key is set. It reports what each source said
and when. None of them is asked whether anything is safe.

`advisory_lookup` reads NVD and CISA's known-exploited list, by CVE id or by words. It reports
what the sources said: a range that ends before a version is NVD's reading of it, and the
vendor's advisory says what is fixed. NVD asks for a pause between calls, and refinery keeps
one.

`attack_lookup` reads MITRE ATT&CK for Enterprise, by technique id or by words. The STIX bundle
is large and changes by the release, not by the day; it is kept for a day under the cache and
read once into a small index for the process. ATT&CK describes behaviour; it does not say who
acted.

### Search

`web_search` searches the web through one of seven backends: `auto` (Brave or Tavily when a key
is set in `[keys]`, else DuckDuckGo), `duckduckgo`, `wikipedia`, `arxiv`, `gdelt`, `brave`,
`tavily`. Eight results unless asked for fewer, twenty-five at the most. A hit is not a source:
fetch it with `web_fetch` to cite it. GDELT answers from here only sometimes — its API refused
requests with 429 when this was built, and the backend was written against a recorded reply —
so a GDELT search can come back empty with the reason named.

## Watch

A watch is a feed, a page or a query read again on its own, so that a run knows what is new.
Surveillance here means watching what a source publishes, never a person: a watch stores what a
source published and says nothing about who read it.

`watch add` names a watch: its kind — `feed` (an RSS or Atom feed), `page` (a page, compared
with its last copy), `search` (the web searched, optionally pinned to one domain with `site`),
or `gdelt` (the news GDELT sees) — its target, and how often, fifteen minutes by default and a
day at the most. `watch list` says when each is next due, `watch run` reads one or every one
that is due, and `watch remove` takes it away. `/watch` lists them and `/watch run` runs what is
due now.

A run keeps the items that were not there the time before, keyed by a guid, a digest of the
content or the address; the `gdelt` kind also keeps a volume line, how many articles matched, by
day. What is new is committed as a card in the transcript. While the TUI is open, the loop runs
the watches that are due on a tick of its own — `[watch] interval_minutes` sets it, and `0`
turns the tick off. There is no daemon: nothing runs while refinery is closed.

## ACH: competing hypotheses

The `ach` tool keeps an analysis of competing hypotheses matrix in the file: a question, the
hypotheses that could answer it as columns, the evidence as rows, and a rating in every cell.
`open` starts one, with two to eight hypotheses. `evidence` adds a row, and no row is written
without the stored source it stands on — `source` is a citation such as `[S12]`, and the row
keeps it. `rate` fills a cell on Heuer's five-point scale: 2 very inconsistent to -2 very
consistent. An unrated cell counts as neutral.

`show` lays the matrix out with each hypothesis's inconsistency total — the lowest total leads —
and names the diagnostics: which single row or column would change the leader, and which rows
discriminate nothing. `/ach` draws the latest matrix with the numbers in its cells, and
`/ach rate <matrix> <evidence> <hypothesis> <score> [note]` overrides a rating from the panel.

A rating is the analyst's judgement, written down with its note so that it can be argued with.
The numbers never call a hypothesis true, and the method names no one a suspect on open
evidence.

## The dossier

The dossier keeps entities and the relations between them, each tied to the stored source that
states it. `dossier_add` adds an entity from a citation, with its kind, its other names and a
note. `dossier_link` adds a relation: from, to, a verb, and the citation that states it, with
`as_of` when the source dates it. `dossier_query` walks from a name, up to four steps out, and
answers with what the kept sources say.

The dossier comes nearest to profiling a person of anything in this harness, so it is held to
its own rules, and they are stated where a reader meets them:

- An entity is added only from a stored public source — a register, a filing, an indictment, a
  news report — never inferred.
- A relation is kept only when a source states it, and the citation is kept with it. Nothing is
  linked on resemblance.
- A query's answer says that it is what the kept sources say, that a missing link means none was
  kept, and that it names no suspect.
- An entity leaves only with its source's number in hand: `/dossier remove <name> <[S#]>`, and
  the removal says what was linked to it.

`/dossier <name>` draws the neighbourhood of an entity on screen, in box characters.
`/dossier export <file>.md [<name>]` writes a Markdown file: the entities, the relations with
their citations, and a Mermaid graph.

## The red team

`/redteam <file | text>` argues against a document, design or plan of yours: a file of the
workspace, or the text as it was given. Four leaves start at once, one stance each — the
adversary states the strongest move against the target, the assumptions stance lists what the
target rests on and the evidence behind each, the effects stance follows one choice to its
second and third order, and the steelman restates the target so a fair reader would prefer it
before saying where it breaks. Each runs on the reading and search tools only, with nothing
that writes and no shell; each writes its critique as its final answer, with a source beside
every claim and what would answer the claim beside the source. A fifth leaf, the synthesis,
ranks what came back by how much the target's author should let each critique change their next
pass.

The report is written to `redteam/<slug>.md`, and the card the job lands with carries its path
and the five highest-ranked claims. A stance that failed is named in the report and the rest
goes on; fewer than three critiques, or a synthesis that fails, fail the job with one sentence
saying what was spent.

The rules every stance runs under are the method's ([docs/SKILLS.md](SKILLS.md) carries it in
full): the target is your own document; a critique argues and does not execute — no working
exploit, no instructions for attacking a real system, no real person as a target; a critique of
a defense names the fix; public sources, cited; what is inferred is marked as inferred. And the
line the report ends on: a critique is an argument, not a finding.

## A decision, weighed

`/decide <question>` runs a decision as one background job. The draft leaf opens it in the
file: a question, two to eight options. It names the criteria and their weights; the challenge
leaf argues each option at its weakest criterion and files the risks — what could go wrong, how
likely, what it costs if it lands, what is done about it beforehand — and the decision points,
what would reopen the decision; the score leaf scores every option against every criterion from
1 to 5, never without the reason for the score. The challenge and the score run at the same
time, and a leaf that fails is named in the report while the rest goes on.

`show` lays the weighted totals out, highest first, with the matrix and the scores with their
reasons beside them, the register, and the points. A pair nobody scored is named as unscored and
left out of the totals — a missing judgement is never read as a zero. A decision point with
`watch: true` becomes a search watch named for the decision, run on the watch tick like any
other.

The job calls `show`, writes `decisions/<slug>.md` — the ranking, the matrix, the register, the
points, and everything the panel answered — and delivers the ranking, one line an option,
highest first. The `decide` tool is on the root registry too, so a run of your own can weigh a
decision without the command. Every answer ends on the line the tool is held to: a score is an
argument written down with its reason, and not a measurement.

## What is in the file

| Tables | Hold |
| :--- | :--- |
| `sources`, `pages`, `pages_fts` | what the tools fetched, in units, searchable; a library file is a source with the workspace path it came from |
| `api_calls` | what a rate-limited key has spent today |
| `watches`, `watch_items` | the watches and what a run has already seen |
| `ach_matrices`, `ach_hypotheses`, `ach_evidence`, `ach_ratings` | the matrices |
| `dossier_entities`, `dossier_aliases`, `dossier_relations` | the dossier, every row with its source's number |
| `decisions`, `decision_options`, `decision_criteria`, `decision_scores`, `decision_risks`, `decision_points` | the decisions `/decide` weighs |
| `games`, `game_sides`, `game_turns`, `game_moves`, `game_indicators` | the wargames ([docs/WARGAMES.md](WARGAMES.md)) |

Every query is checked against the real schema when the crate is built, from the metadata in
`.sqlx/`, the one cache at the repository's root; the tables are made by the files under
`crates/memory/migrations/` when the file opens, by the memory crate's one migrator, `MIGRATOR`.
The store's code lives under `crates/memory/src/`: the sources in `sources.rs`, the citation
check in `cite.rs`, the watches in `watches.rs`, the matrix in `ach.rs`, the dossier in
`dossier.rs`, and the decisions in `decisions.rs`. The tools that read and write it live in the
tools crate: the library under `crates/tools/src/library.rs` and `library/`, the watch tool
under `watch.rs` and `watch/`, the matrix tool under `ach.rs` and `ach/`. The shell half,
`refinery memory`, is `src/loop_v1/memory_cli.rs`, in the application beside the other command
lines. The red team is
`src/loop_v1/redteam.rs` with its stances, target and job beside it; the decision job is
`src/loop_v1/decide.rs`, and the `decide` tool in `src/loop_v1/decide/tool.rs`.
