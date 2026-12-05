# Native tool suite and the LINE#HASH protocol

All filesystem tools resolve paths through `tools::workspace::resolve_workspace_path`, enforcing that every operation (including symlinks and not-yet-created targets) stays strictly inside the canonical workspace root.

To prevent stale-line edits without requiring brittle exact-block string matching, read/search tools emit **1-based line numbers paired with a 2-hex-digit FNV-1a content checksum** (`LINE#HASH`, e.g. `42#a7`):

1. **Orient**:
   - `read_directory`: Lists directories and UTF-8 line counts while skipping `.git`, `target`, `node_modules`, etc.
   - `file_outline`: Extracts top-level `use` import blocks, declarations (`mod`, `struct`, `enum`, `trait`, `impl`, `fn`, `const`, `type`) with `START#HASH..END#HASH` spans and `[#[attr] LINE#HASH]` annotations, or Markdown `#` headings.
   - `grep`: Regex search returning unescaped `file:LINE#HASH|text` match lines and `file:LINE#HASH:text` context lines.
2. **Inspect**:
   - `read_file`: Reads unescaped `LINE#HASH|text` spans via `start_line`/`end_line`, multi-slice `ranges` (`"1-25, 110-140, -20"`), `tail`, or one-turn `symbol` lookup (`"Composer::handle_key"` or Markdown section titles).
   - `workspace_diff`: Unified diff viewer (`workspace_diff`) supporting working tree changes, git diff, or named checkpoints with line stat summaries (`+ins, -del`).
3. **Edit**:
   - `patch_lines`: Atomically applies batches of non-overlapping `replace`, `sub` (anchored `find` + `replace` substring micro-edits with optional `all: true`), `insert_before`, `insert_after`, `append`, or `delete` operations verified against `LINE#HASH` and returns post-edit previews (or 1-line confirmation when `compact: true`).
   - `append_file`: Appends text at EOF without reading the file first (creating parent directories/file if missing) and returns fresh tail `LINE#HASH` anchors (supports `compact: true`).
   - `write_file`, `create_directory`, `move_file`, `delete_file`: Full-file and directory lifecycle operations.
4. **Verify**:
   - `cargo_verify`: One-shot verification pipeline (`cargo fmt` + `cargo check --all-targets` + `cargo test`) that clears the harness's dirty-edit verification gate.
   - `cargo_check` (supports `clippy: true`): Parses Cargo's JSON stream via `serde`, deduplicates diagnostics across targets, and injects live `LINE#HASH|code` anchors for zero-read error fixes.
   - `cargo_test` & `cargo_fmt`: Structured pass/fail counts with `LINE#HASH` panic anchors on failure, plus workspace formatting.
   - **Automatic Verification Gate**: Mutations to `.rs` / `Cargo.toml` files mark the workspace unverified (surfaced in tool outputs and as `▲ N unverified` on the TUI status line) and automatically trigger a verification pass if a turn concludes with unverified build edits.
5. **Context Window & Token Optimization**:
   - **Intelligent Tombstoning (`agent/prune.rs`)**: Automatically prunes stale/superseded `read_file` outputs when files are read or modified again, tombstones failed edit traces once resolved by a subsequent successful edit, and compacts stale `grep` searches to prevent dead-weight context.
   - **Minimized Tool Schemas**: Stripped redundant prompt boilerplate from all 37 native tools to save thousands of tokens on every LLM turn.
   - **MCP starts off**: No MCP process is spawned at launch. `/mcp` lists the configured servers and which are on; `/mcp on [server|*]` connects them at a safe turn boundary (an alias, `/mcp discover`, still works), reusing their real schemas, merging them deterministically, and rebuilding the active agent; `/mcp off [server|*]` stops them again. To connect servers during boot instead, set `[mcp] lazy = false`. The servers themselves come from `mcp_servers` in the config, or the built-in set when it is omitted.
   - **Bounded model I/O**: `read_file` and `file_outline` cap batches at 12 targets, `grep(compact=true)` returns reusable `LINE#HASH` anchors, narrow `code_context` defaults to definitions, and patch previews return only fresh changed-line anchors.
   - **Revision-aware edits**: `read_file` exposes a full-content `rev`; `patch_lines(expected_rev=...)` rejects stale source before writing and reports old→new revisions, including rollback identity. Successful full verification records `source_rev`; integration status compares it with current source and reports `current`, `stale`, `pending`, or `unrecorded`.
   - **Checkpoint provenance**: complete checkpoints record the source fingerprint from captured bytes; list/diff reports current matches when known, while partial or legacy checkpoints remain explicitly unknown.
   - **Compact delivery state**: `swarm_orchestrate(action=status)` distinguishes dirty host work from landed commits. Convoy/worktree and delegation `status`/`list` reads are compact by default; completed delegation `result` reads are full by default, with explicit `summary_only=true` available.
   - **Build/source provenance**: `swarm_orchestrate(action=status)` includes a `build` object and `/status` shows the same comparison interactively. A shared std-only FNV-1a collector hashes sorted relative source files/embedded assets (including non-Rust assets) and Cargo build manifests, never docs, operator `prompt.txt`, credentials, Git metadata, timestamps, or absolute paths. `source_drift` requires restart; source-identical `head_drift` does not; unavailable comparisons remain `unverified` rather than false certainty.
   - **Safe host landing**: after an explicit user request, root-only `commit_host_patch` runs full verification, saves a full checkpoint, rechecks the verified source fingerprint immediately before commit, and commits only the active workspace without stashing or resetting unrelated state.
   - **Subagent usage visibility**: JSON and text reports expose resolved role/model, prompt/completion/cached tokens, provider-cost availability, turns, and budget stop reasons. New delegations default to concise summaries; `delegate_task(action=result)` retrieves full output by default, while `summary_only=true` requests a compact result.
6. **Draw**:
   - `image_gen`: writes a PNG into the workspace. `prompt` is the caption; `engine` is `local` (SD-Turbo on this machine, 512 px, free) or `cloud` (the provider's image model over the OpenAI Images API, 1024 px, about a cent); `aspect` is `square` (the default), `landscape` or `portrait`; `path` defaults to `images/<prompt>.png`, and a file already there is never written over (`-2`, `-3`, … are taken instead).
   - **Pinned downloads**: the first local draw fetches the engine from one stable-diffusion.cpp release and the three files of SD-Turbo from one commit of its repository, each checked against a SHA-256 recorded in the source, resuming an interrupted download by range. The archive is unpacked by a zip reader of our own (`image/zip.rs`, on `flate2`) that writes plain files only.
   - **A text result, for a model that cannot see**: the call returns a small JSON record (`engine`, `note`, `path`, `price`, `size`, `took`) and never the image, so the text-only model on this machine uses the tool as well as any other. An image service that will not take the shape asked for is asked for a square, once.
   - `image_gen` is a write to the approval gate: nothing is fetched or billed before your `y`.
7. **Data and documents**:
   - `csv_profile`: Profiles a workspace CSV or TSV before anything else is done with it: the rows, the delimiter (sniffed, or named), and per column the type, the nulls, the distinct count, the range, the mean and the top values. A file is 8 MiB at most; 200,000 rows and 24,000 characters of output unless raised, 1,000,000 rows and 60,000 characters at the most.
   - `pdf_read`: Bounded text from chosen pages of a workspace PDF (`pages: "1-3,7"`), 24,000 characters unless raised and 60,000 at the most.
8. **Lookups**: three tools that go to the network for one answer each. Each is a `network` call at the approval gate.
   - `dns_lookup`: A domain's A, AAAA, MX, TXT, NS, SOA, CAA or SRV records (a summary of six by default), or the name behind an IP (`PTR`). `resolver` names one in place of the system's.
   - `tls_cert`: The certificate a host presents over TLS: subject, issuer, validity and days left, alternative names, key and signature algorithm, and the chain. Every chain is accepted on purpose, so an expired or self-signed certificate can be read; nothing is sent over the connection but the handshake.
   - `http_headers`: The status line and headers a URL answers with, for every hop of its redirect chain (8 by default, 10 at the most). The body is never read; a server that refuses `HEAD` is asked again with `GET`.
9. **Skills and notes**:
   - `skill`: `list` names the skills installed, `load <name>` puts a whole method into the instructions from the next turn, and `read <name> <path>` opens one file from inside the skill's folder. [docs/SKILLS.md](SKILLS.md)
   - `recall`, `remember`: The model's side of the notes kept in one SQLite file between sessions. [docs/MEMORY.md](MEMORY.md)
10. **Planned**: eight tools with their name, description and arguments in `tools/planned.rs`, and mounted nowhere until their body is written. A test keeps them unmounted: their `call` is a `todo!()`, which in a tool a model could reach would end a run.
   - `advisory_lookup`: One public advisory by CVE ID, or the known-exploited list by a keyword (NVD, CISA KEV).
   - `contract_lookup`: US federal awards by recipient, agency or NAICS code, from USASpending's public API.
   - `image_read`: What is in an image file in the workspace. It needs a model that sees.
   - `spc_chart`: A control chart for one numeric column of a workspace CSV: the centre line, the three-sigma limits, the points beyond them, and the runs on one side.
   - `datasheet_lookup`: A part's datasheet by part number: who makes it, the package, the supply and temperature range, and a link to the PDF.
   - `country_profile`: Public indicators for a country from the World Bank: population, GDP, GDP per capita, inflation, unemployment, trade, each with the year it was measured.
   - `case_lookup`: One US court case by citation or docket, from a public source: the court, the dates, the citation, and where the opinion begins.
   - `edgar_filing`: A US public company's filings from SEC EDGAR by ticker or CIK: the form, the period, the date filed, and the link to the document.
