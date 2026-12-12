# Native tool suite and the LINE#HASH protocol

Seventy-six native tools are mounted in the root registry. Sixty-one of them are the tools
crate's, a tool a file or a directory under `crates/tools/src/`, and the module doc of the crate's
`lib.rs` lists them by module. Seven are the memory crate's: `recall`, `remember`,
`source_search`, `source_open` and the three dossier tools. The other eight are the application's,
each beside what it drives: the swarm's own four, the decision tool, the two image tools, and the
skill tool. Mounting is not
exposure: the active profile narrows what a session's model sees, and the model on this machine
keeps its seven.

All filesystem tools resolve paths through `tools::workspace::resolve_workspace_path`, enforcing that every operation (including symlinks and not-yet-created targets) stays strictly inside the canonical workspace root.

To prevent stale-line edits without requiring brittle exact-block string matching, read/search tools emit **1-based line numbers paired with a 2-hex-digit FNV-1a content checksum** (`LINE#HASH`, e.g. `42#a7`):

1. **Orient**:
   - `read_directory`: Lists directories and UTF-8 line counts while skipping `.git`, `target`, `node_modules`, etc.
   - `file_outline`: Extracts top-level `use` import blocks, declarations (`mod`, `struct`, `enum`, `trait`, `impl`, `fn`, `const`, `type`) with `START#HASH..END#HASH` spans and `[#[attr] LINE#HASH]` annotations, or Markdown `#` headings.
   - `grep`: Regex search returning unescaped `file:LINE#HASH|text` match lines and `file:LINE#HASH:text` context lines.
   - `find_symbol`: One symbol by name, resolved to its file and span.
   - `inspect_crate`: Read-only reads of a dependency's source and symbols as the lockfile pins them.
   - `ast_query`: AST-aware Rust queries, signature extraction, and validation of a snippet.
2. **Inspect**:
   - `read_file`: Reads unescaped `LINE#HASH|text` spans via `start_line`/`end_line`, multi-slice `ranges` (`"1-25, 110-140, -20"`), `tail`, or one-turn `symbol` lookup (`"Composer::handle_key"` or Markdown section titles).
   - `code_context`: A narrow context for an edit: definitions, callers, or imports around a name.
   - `workspace_diff`: Unified diff viewer (`workspace_diff`) supporting working tree changes, git diff, or named checkpoints with line stat summaries (`+ins, -del`).
3. **Edit**:
   - `patch_lines`: Atomically applies batches of non-overlapping `replace`, `sub` (anchored `find` + `replace` substring micro-edits with optional `all: true`), `insert_before`, `insert_after`, `append`, or `delete` operations verified against `LINE#HASH` and returns post-edit previews (or 1-line confirmation when `compact: true`).
   - `append_file`: Appends text at EOF without reading the file first (creating parent directories/file if missing) and returns fresh tail `LINE#HASH` anchors (supports `compact: true`).
   - `write_file`, `create_directory`, `move_file`, `delete_file`: Full-file and directory lifecycle operations.
   - `refactor_rename`: Comment- and string-safe identifier rename across files.
   - `checkpoint_workspace`: Save the workspace state, list checkpoints, and restore one.
4. **Verify**:
   - `cargo_verify`: One-shot verification pipeline (`cargo fmt` + `cargo check --all-targets` + `cargo test`) that clears the harness's dirty-edit verification gate.
   - `cargo_check` (supports `clippy: true`): Parses Cargo's JSON stream via `serde`, deduplicates diagnostics across targets, and injects live `LINE#HASH|code` anchors for zero-read error fixes.
   - `cargo_test` & `cargo_fmt`: Structured pass/fail counts with `LINE#HASH` panic anchors on failure, plus workspace formatting.
   - **Automatic Verification Gate**: Mutations to `.rs` / `Cargo.toml` files mark the workspace unverified (surfaced in tool outputs and as `▲ N unverified` on the TUI status line) and automatically trigger a verification pass if a turn concludes with unverified build edits.
5. **Context Window & Token Optimization**:
   - **Intelligent Tombstoning (`agent/prune.rs`)**: Automatically prunes stale/superseded `read_file` outputs when files are read or modified again, tombstones failed edit traces once resolved by a subsequent successful edit, and compacts stale `grep` searches to prevent dead-weight context.
   - **Minimized Tool Schemas**: Stripped redundant prompt boilerplate from all 76 native tools to save thousands of tokens on every LLM turn.
   - **MCP starts off**: No MCP process is spawned at launch. `/mcp` lists the configured servers and which are on; `/mcp on [server|*]` connects them at a safe turn boundary (an alias, `/mcp discover`, still works), reusing their real schemas, merging them deterministically, and rebuilding the active agent; `/mcp off [server|*]` stops them again. To connect servers during boot instead, set `[mcp] lazy = false`. The servers themselves come from `mcp_servers` in the config, or the built-in set when it is omitted.
   - **Bounded model I/O**: `read_file` and `file_outline` cap batches at 12 targets, `grep(compact=true)` returns reusable `LINE#HASH` anchors, narrow `code_context` defaults to definitions, and patch previews return only fresh changed-line anchors.
   - **Revision-aware edits**: `read_file` exposes a full-content `rev`; `patch_lines(expected_rev=...)` rejects stale source before writing and reports old→new revisions, including rollback identity. Successful full verification records `source_rev`; integration status compares it with current source and reports `current`, `stale`, `pending`, or `unrecorded`.
   - **Checkpoint provenance**: complete checkpoints record the source fingerprint from captured bytes; list/diff reports current matches when known, while partial or legacy checkpoints remain explicitly unknown.
   - **Compact delivery state**: `swarm_orchestrate(action=status)` distinguishes dirty host work from landed commits. Convoy/worktree and delegation `status`/`list` reads are compact by default; completed delegation `result` reads are full by default, with explicit `summary_only=true` available.
   - **Build/source provenance**: `swarm_orchestrate(action=status)` includes a `build` object and `/status` shows the same comparison interactively. A shared std-only FNV-1a collector hashes sorted relative source files/embedded assets (including non-Rust assets) and Cargo build manifests, never docs, operator `prompt.txt`, credentials, Git metadata, timestamps, or absolute paths. `source_drift` requires restart; source-identical `head_drift` does not; unavailable comparisons remain `unverified` rather than false certainty.
   - **Safe host landing**: after an explicit user request, root-only `commit_host_patch` runs full verification, saves a full checkpoint, rechecks the verified source fingerprint immediately before commit, and commits only the active workspace without stashing or resetting unrelated state.
   - **Subagent usage visibility**: JSON and text reports expose resolved role/model, prompt/completion/cached tokens, provider-cost availability, turns, and budget stop reasons. New delegations default to concise summaries; `delegate_task(action=result)` retrieves full output by default, while `summary_only=true` requests a compact result.
6. **Delegation and the swarm** (the tools' procedures are [docs/SWARM_RUNBOOK.md](SWARM_RUNBOOK.md)'s):
   - `delegate_task`: A background subagent under a role — `research`, `polecat` (alias `engineer`), the two leads, or one of the forty specialists — with its own tool pack, method and budget.
   - `swarm_orchestrate`: The Convoy surface: create, dispatch, list, show, refinery, escalations, worktrees, config, health.
   - `escalate_blocker`: A worker's way to stop its turn with a structured blocker instead of guessing. Mounted on every child sandbox, never on the host server.
   - `commit_host_patch`: Root-only, after an explicit ask: verified, checkpointed, host-only commit.
   - `shell`: One command, in its own process group, killed on its timeout. It asks every time — under the root and under a subagent alike — and the model reads what it printed.
7. **Draw and see**:
   - `image_gen`: writes a PNG into the workspace. `prompt` is the caption; `engine` is `local` (SD-Turbo on this machine, 512 px, free) or `cloud` (the provider's image model over the OpenAI Images API, 1024 px, about a cent); `aspect` is `square` (the default), `landscape` or `portrait`; `path` defaults to `images/<prompt>.png`, and a file already there is never written over (`-2`, `-3`, … are taken instead).
   - **Pinned downloads**: the first local draw fetches the engine from one stable-diffusion.cpp release and the three files of SD-Turbo from one commit of its repository, each checked against a SHA-256 recorded in the source, resuming an interrupted download by range. `/models install sd-turbo` fetches the model ahead of the first image. The archive is unpacked by a zip reader of our own (the base crate's `zip.rs`, on `flate2`) that writes plain files only.
   - **A text result, for a model that cannot see**: the call returns a small JSON record (`engine`, `note`, `path`, `price`, `size`, `took`) and never the image, so the text-only model on this machine uses the tool as well as any other. An image service that will not take the shape asked for is asked for a square, once.
   - `image_gen` is a write to the approval gate: nothing is fetched or billed before your `y`.
   - `image_read`: What is in a picture of the workspace, said by a model that sees. The picture is read the way `/paste` reads one (a PNG, JPEG, WebP or GIF, 12 MiB at most). With a provider key it is one call to the session's model, and the answer says what the call spent and that a model's reading can be wrong. With the model on this machine, a small vision model beside it (LFM2.5-VL-450M, 902 MB) reads the picture on the same machine; the first call fetches it, and where the engine has no build for this platform the tool says so without fetching anything.
8. **Data and documents**:
   - `csv_profile`: Profiles a workspace CSV or TSV before anything else is done with it: the rows, the delimiter (sniffed, or named), and per column the type, the nulls, the distinct count, the range, the mean and the top values. A file is 8 MiB at most; 200,000 rows and 24,000 characters of output unless raised, 1,000,000 rows and 60,000 characters at the most.
   - `spc_chart`: A control chart for one numeric column of a workspace CSV or TSV: the centre line and three-sigma limits from the file's own variation (moving range, or subgroup ranges), the points beyond them, runs of eight on one side, and trends of six. A signal is a reason to look for a cause, not a verdict.
   - `pdf_read`: Bounded text from chosen pages of a workspace PDF (`pages: "1-3,7"`), 24,000 characters unless raised and 60,000 at the most.
   - `pdf_write`: Wrapped text paginated into an A4 PDF in the workspace, written as an atomic replace.
   - `xlsx_read`: A window of a workspace spreadsheet — a sheet, a range — as a bounded Markdown table, read without being kept.
9. **The web, kept as sources**: what these read is kept as a dated source with a number, to cite as `[S12]`. [docs/ANALYSIS.md](ANALYSIS.md) has the whole of it.
   - `web_fetch`: A page as text, or a PDF a page at a time. A copy fetched within the day is served again unless `refresh: true`. A site that answers a browser and not a script says so, and says to save the page and `library_add` it.
   - `docs_search`: Technical documentation through DuckDuckGo's HTML, with an optional `site` filter.
   - `web_search`: The web through a backend: `auto` (Brave or Tavily when a key is set, else DuckDuckGo), `duckduckgo`, `wikipedia`, `arxiv`, `gdelt`, `brave`, `tavily`. A hit is not a source.
   - `wayback_fetch`: A page as the Wayback Machine captured it — the latest, the first, or one at a date — kept with origin `wayback`; `compare_with` returns the difference between two captures.
   - `wayback_lookup`: The captures there are for a page, bounded and date-filtered.
   - `feed_read`: An RSS or Atom feed, each item kept as a source with its own date; twenty items unless asked, a hundred at the most.
   - `watch`: A feed, a page or a query read again on its own, with what is new kept, and a volume line for a `gdelt` watch. Actions `add`, `list`, `run`, `remove`.
   - `source_search`, `source_open`: Find the stored sources by their words; read one by its number, a unit at a time.
   - `library_add`, `library_search`: A PDF, Word, PowerPoint, spreadsheet, text or Markdown file of the workspace kept as a source, a page, slide or sheet at a time, and the search over what is kept.
10. **Analysis in the file** ([docs/ANALYSIS.md](ANALYSIS.md)):
   - `ach`: The analysis of competing hypotheses: `open` a matrix over a question, add `evidence` a row at a time — no row without the stored source it stands on — `rate` a cell from 2 very inconsistent to -2 very consistent, and `show` totals each hypothesis's inconsistencies.
   - `decide`: A decision weighed and kept in the file: `open` a question with its options, `criterion` a criterion with its weight, `score` an option against a criterion from 1 to 5 — never without the reason — `risk` a line of the register with its likelihood, impact and mitigation, `decision_point` for what would reopen the decision (one of them can become a search watch named for the decision), and `show` for the weighted totals, the matrix, the register and the points. A pair nobody scored is left out of the totals, never read as a zero. It refuses a score without a reason, an option or a criterion the decision does not hold, and a second decision for a question already kept.
   - `dossier_add`, `dossier_link`, `dossier_query`: Entities and relations, each tied to the stored source that states them; a query walks from a name and answers with what the kept sources say.
11. **Who a name, a network and an address are**: three tools that read what a name publishes about itself, and three that read who it is registered to. Each is a `network` call at the approval gate; each answer says which source gave it.
   - `dns_lookup`: A domain's A, AAAA, MX, TXT, NS, SOA, CAA or SRV records (a summary of six by default), or the name behind an IP (`PTR`). `resolver` names one in place of the system's.
   - `tls_cert`: The certificate a host presents over TLS: subject, issuer, validity and days left, alternative names, key and signature algorithm, and the chain. Every chain is accepted on purpose, so an expired or self-signed certificate can be read; nothing is sent over the connection but the handshake.
   - `http_headers`: The status line and headers a URL answers with, for every hop of its redirect chain (8 by default, 10 at the most). The body is never read; a server that refuses `HEAD` is asked again with `GET`.
   - `rdap_lookup`: Who a domain, an IP or an ASN is registered to, from rdap.org.
   - `cert_history`: The certificates issued for a domain, from Cert Spotter's log of issuances.
   - `host_profile`: What Shodan's InternetDB has on an address, plus RIPEstat for its network and ASN.
12. **Indicators, mail and lists**:
   - `ioc_extract`: The indicators a text or a workspace file names — addresses, domains, URLs, hashes, CVE ids — read locally, the network untouched.
   - `ioc_check`: What the public sources publish about one indicator: NVD, CISA's known-exploited list and OSV for a CVE; Shodan's InternetDB for an address; VirusTotal's engines for a domain or a hash when a key is set. It reports what each said; none of them is asked whether anything is safe.
   - `email_headers`: What a mail's headers state, read locally: the received chain, what a receiver found checking SPF, DKIM and DMARC, and a From that parts from a Reply-To. It does not say a mail is genuine.
   - `sanctions_check`: Whether a name is on OFAC's SDN list or the UN's consolidated list, both kept a day under the cache. It answers match, possible match or no match, and never "cleared", and says which lists it read.
   - `advisory_lookup`: One vulnerability by CVE id, or the known-exploited list by words, from NVD and CISA KEV.
   - `attack_lookup`: MITRE ATT&CK for Enterprise by technique id or by words, from its STIX bundle, read once into a small index. It describes behaviour; it does not say who acted.
13. **The machine reads itself** ([docs/HOST_AUDIT.md](HOST_AUDIT.md)): one tool, read-only, and never a proof that anything is clean.
   - `host_audit`: This machine read, layer by layer, for what should not be running, listening or starting on its own. Actions `listeners`, `processes`, `persistence`, `accounts`, `boot`, `logins`, `changes` (with `days`, 1 to 30, three by default), `trust`, `packages`, and `summary` for the flags of the quick layers in one answer. It reads `/proc` and the filesystem where it can and otherwise runs one of eight system commands by absolute path in a cleared environment. It changes nothing, never runs `sudo`, reaches no network, and never prints a secret. It is the machine telling on itself, and no run of it calls a machine clean; what it reads goes to the model that called it, so a local model keeps it on the machine. On macOS and Windows every action names the `shell` command that does the same, and stops.
14. **The public record**: federal awards, bills, government documents, reports, filings and cases. Each answer says which source and when, and ends with the address to fetch for a citation.
   - `contract_lookup`: US federal contracts and orders by recipient, agency, NAICS code or fiscal year, from USAspending.
   - `congress_search`: Bills from Congress.gov's v3 API, matched here on titles.
   - `govinfo_search`: The Government Publishing Office's documents, by keyword and optionally by collection.
   - `crs_search`: The Congressional Research Service's reports, from EveryCRSReport.
   - `edgar_filing`: A public company's filings from SEC EDGAR, by company, form and count.
   - `case_lookup`: A US court case by citation or docket, through CourtListener.
   - `country_profile`: A country's public indicators from the World Bank, six years with the year each value was measured; an indicator that stopped is shown as stopped, never as zero.
   - `datasheet_lookup`: A part's datasheet: the search finds it, page 1 is shown as the maker wrote it, and the whole PDF is kept as a source.
   - `sam_lookup`: SAM.gov's opportunities, registrations and exclusions, with a key and a budget: at most eight calls a day of its own, answers cached a day, and a refusal that says what is left. No exclusion found is not a clearance.
15. **The feeds**: what public receivers broadcast, around a place.
   - `flight_track`: The aircraft ADS-B receivers reported around a point, or one by its callsign or transponder address: position, altitude, speed, course and the age of the report. adsb.fi answers by default, OpenSky second.
   - `ship_track`: The vessels AIS receivers reported, in a bounding box or one by its MMSI, with its track when asked. Open Waters AIS answers by default, Digitraffic for the Baltic.
   - Both answers say which feed answered and when, and that a feed is what receivers heard, not a complete picture.
16. **Skills and notes**:
   - `skill`: `list` names the skills installed, `load <name>` puts a whole method into the instructions from the next turn, and `read <name> <path>` opens one file from inside the skill's folder. [docs/SKILLS.md](SKILLS.md)
   - `recall`, `remember`: The model's side of the notes kept in one SQLite file between sessions. [docs/MEMORY.md](MEMORY.md)

## What each source allows

Every lookup says which source answered and when. A key is optional everywhere a key can help
at all, and is set in `[keys]` in a config file ([docs/CONFIGURATION.md](CONFIGURATION.md));
each is also read from its own variable, `BRAVE_API_KEY` and so on. A key is named in what a
tool says, never printed.

| Source | Tool | Without a key | With one, or anyway |
| :--- | :--- | :--- | :--- |
| DuckDuckGo HTML | `docs_search`, `web_search` | answers | the default behind `auto` |
| Wikipedia, arXiv | `web_search` | answers | |
| GDELT | `web_search`, `watch` | answers sometimes | refused with 429 from here when built; the backend keeps a recorded reply |
| Brave, Tavily | `web_search` | not asked | `auto` prefers them when a key is set |
| rdap.org | `rdap_lookup` | answers | |
| Cert Spotter | `cert_history` | answers | |
| Shodan InternetDB, RIPEstat | `host_profile`, `ioc_check` | answers | |
| NVD | `advisory_lookup`, `ioc_check` | answers | a pause between calls is kept, as NVD asks |
| CISA KEV | `advisory_lookup`, `ioc_check` | answers | |
| OSV | `ioc_check` | answers | the versions a CVE's packages fixed |
| VirusTotal | `ioc_check` | not asked | a domain or a file hash, with a key |
| OFAC SDN, UN consolidated | `sanctions_check` | answers | each list kept a day under the cache |
| USAspending | `contract_lookup` | answers | contracts and orders only |
| Congress.gov v3, GovInfo | `congress_search`, `govinfo_search` | answers on the shared demo key, rate-limited | a free api.data.gov key lifts it |
| EveryCRSReport | `crs_search` | answers | the report PDFs are fetched for a citation |
| CourtListener | `case_lookup` | refuses | **needs** a free token |
| SEC EDGAR | `edgar_filing` | answers | the request names a contact, as EDGAR's fair-access rule asks; `edgar_contact` sets it |
| World Bank | `country_profile` | answers | |
| SAM.gov | `sam_lookup` | refuses | **needs** a free key, about ten calls a day; refinery budgets eight and caches a day |
| adsb.fi | `flight_track` | answers | a request a second; personal, non-commercial use |
| OpenSky | `flight_track` | answers, latest positions only | a daily allowance; the answer says what is left |
| Open Waters AIS | `ship_track` | answers | 120 requests a minute; the answer carries the feed's attribution |
| Digitraffic | `ship_track` | answers | the Baltic; CC BY 4.0 |
| Wayback Machine | `wayback_fetch`, `wayback_lookup` | answers | a capture is kept with origin `wayback` |
| ATT&CK Enterprise STIX | `attack_lookup` | answers | the bundle kept a day, read once into an index |
