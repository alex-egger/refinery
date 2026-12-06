# Architecture & module map

Where the code lives. A few entries predate the standalone extraction and may have moved; the top-level shape is current.

```text
src/
├── main.rs                    # Binary entry point (`ExitCode` error reporting)
├── lib.rs                     # Crate root (`Result<T>`, `AnyError`, `loop_v1`)
├── system.md                  # Embedded system prompt guiding self-improvement & tool workflow
└── loop_v1/
    ├── agent.rs               # Interactive Tokio `select!` loop, prompt queue, TUI frame driver & bounded shutdown
    ├── agent/
    │   ├── commands.rs        # Slash/:ex dispatcher (help, status, model, budget, tasks, swarm, …)
    │   ├── commands/          # Command handlers: ach, audit, budget, compaction, decide, dossier, game, help, memory, parsing, paste, permissions, redteam, skills, sources, status, summary, tasks, wargame, watch
    │   ├── event_loop.rs      # The session loop's arms: MCP toggles, skill rebuilds, the watch tick
    │   ├── turn.rs            # Streaming multi-turn state machine with `429` backoff & step recovery
    │   ├── turn/              # Stream, rate-limit and tool-step recovery helpers
    │   ├── prune.rs           # Tombstoning/compaction of stale tool output and context budgets
    │   ├── swarm_commands.rs  # TUI adapters for `/swarm`, `/convoy`, `/refinery`, `/escalations`, `/worktrees`
    │   ├── swarm_jobs.rs      # Async background TUI jobs (dispatch/refinery), handles & bounded drain shutdown
    │   ├── events.rs          # Subagent/swarm completion notifications in scrollback
    │   └── session.rs         # Session token/cost summary, and the scope a briefed run is spawned under
    ├── budget.rs              # Turn/session token & USD caps and subagent turn budgeting
    ├── dotenv.rs / dotenv/    # Typed config (`config.rs`, with `[keys]`, `[watch]`, `[wargame]`), and the key lookup order (`load.rs`)
    ├── llm_retry.rs           # `serde` provider error classification & `429`/`5xx` exponential backoff (`llm_retry/` helpers)
    ├── base64.rs              # Standard base64 with padding, for images in and out of prompts and APIs
    ├── image/                 # Drawing an image: `mod.rs` (which engine, and the plan), `local.rs` (SD-Turbo on this machine), `cloud.rs` (the Images API), `fetch.rs` (pinned, resumable downloads), `zip.rs` (the engine's archive)
    ├── clipboard.rs           # An image from the system clipboard, as a part of the next prompt
    ├── mentions.rs            # `@path` expansion into a prompt, and the `$ ` shell line
    ├── mcp.rs                 # Concurrent MCP child-process bootstrap with bounded startup timeouts
    ├── model.rs               # `ModelSpec` presets, the per-provider `rig::Agent` builder, and token/USD accounting
    ├── headless.rs            # Thin short-lived CLI facade (`refinery swarm`) for offline/status ops
    ├── headless/              # Headless execution handlers and split test suite (offline status, config, creation)
    ├── swarm.rs               # Gas Town-style orchestration: Mayor → Rig Lead → Convoy Lead → Polecat/Scout
    ├── swarm/
    │   ├── types.rs           # Roles, aliases, depth limits, `SwarmConfig`, `OrchestratorMode`
    │   ├── specialists.rs     # The one list of the read-only specialists: an entry a specialist, every table below generated from it
    │   ├── role_launch.rs     # Validated launch aliases (`rig_lead`, `epic_lead`, `architect`, …)
    │   ├── convoy/            # DAG validation, wave claiming, generation-fenced task state, escalations
    │   ├── orchestrate/       # `swarm_orchestrate` schema, dispatch, health gate, rendering
    │   ├── persistence/       # `.git/loop/convoys.json` atomic snapshots, repo lock, crash recovery
    │   ├── refinery/          # Verified merge queue, journaling, bisection, host fast-forward
    │   ├── refinery_guards/   # Clean-host, acceptance-filter, and backup-ref preservation guards
    │   ├── runtime/           # Per-Convoy supervisor (`scheduler.rs`, `control.rs`), wave dispatch, completion, refinery retries
    │   ├── worktree/          # `.loop-worktrees` provisioning, commit, listing, guarded prune
    │   ├── escalate.rs        # Worker `escalate_blocker` tool & structured escalation records
    │   ├── formulas.rs        # Built-in Convoy templates (`recon-plan-execute`, …)
    │   └── witness.rs         # Deterministic stall/loop detection for subagents
    ├── wargame.rs / wargame/  # The matrix game: `scenario.rs`, `briefing.rs`, `engine/` (the state machine, the ruling parser, a side's run, the white cell, the after-action leaf), `tabs.rs` (the game a tab holds, and the white-cell hand-off), `tools.rs` (`make_move`, `rule`), `log.rs`, `cli.rs`
    ├── skills.rs              # Skills: the built-ins, the user's and a workspace's; the index in the prompt, and the `skill` tool
    ├── prompt_invariant.rs    # The guard: a prompt names only tools the configuration that ships it exposes
    ├── memory/                # One SQLite file: `notes.rs`, `ledger.rs`, `sources.rs`, `cite.rs`, `watches.rs`, `ach.rs`, `dossier.rs`, `decisions.rs`, `games.rs`, `source_tools.rs`, `tools.rs`, `cli.rs`
    ├── redteam.rs / redteam/  # `/redteam`: the stances, the target, the job, the report and its card
    ├── decide.rs / decide/    # `/decide`: the draft, challenge and score leaves, the report, the slug
    ├── tools.rs               # `ToolRegistry` mounting 76 native tools + dynamic MCP tools; `ROOT_NATIVE_TOOL_NAMES` in `tools/registry.rs` is the list
    ├── tools/
    │   ├── workspace.rs       # Canonical sandboxing, `LineAnchor`/`LineHash`, & `VerificationTracker`
    │   ├── fs_read.rs         # `read_directory` and `read_file` (`ranges`, `tail`, `symbol`)
    │   ├── outline.rs         # `file_outline` (imports, `[#[attr]]` anchors, code & Markdown spans)
    │   ├── grep.rs            # `grep` (regex search with merged context windows)
    │   ├── diff.rs            # `workspace_diff` (pure-Rust LCS unified diff & git diff inspector)
    │   ├── fs_write.rs        # `patch_lines` (`sub`/`append`/`compact`), `append_file`, `write_file`, `move_file`, `delete_file`
    │   ├── cargo.rs           # `cargo_verify`, `serde`-parsed `cargo_check`/`clippy`, `cargo_test`, `cargo_fmt`
    │   ├── image_gen.rs       # `image_gen`: a PNG drawn into the workspace, on this machine or in the cloud
    │   ├── image_read.rs       # `image_read`: what a workspace picture shows, said by a model that sees
    │   ├── osint.rs           # `dns_lookup`, `tls_cert`, `http_headers`: one answer each from a host
    │   ├── osint_lookup.rs     # `rdap_lookup`, `cert_history`, `host_profile`
    │   ├── ioc.rs / mail.rs / sanctions.rs  # `ioc_extract`/`ioc_check`; `email_headers`; `sanctions_check`
    │   ├── public_record.rs    # `contract_lookup`, `congress_search`, `govinfo_search`, `crs_search`, `edgar_filing`, `case_lookup`
    │   ├── attack.rs / advisory.rs  # `attack_lookup` (the ATT&CK STIX index); `advisory_lookup` (NVD, CISA KEV)
    │   ├── country.rs / datasheet.rs / spc.rs / sam.rs  # `country_profile`; `datasheet_lookup`; `spc_chart`; `sam_lookup`
    │   ├── feeds.rs            # `flight_track`, `ship_track`: ADS-B and AIS
    │   ├── web.rs / search.rs / wayback.rs / rss.rs / kept.rs / watch.rs  # `web_fetch` kept as a source, `docs_search`, `web_search`, the Wayback Machine, `feed_read`, the cache, `watch`
    │   ├── library.rs / ach.rs  # The library (`library_add`, `library_search`, `xlsx_read`); the ACH matrix
    │   ├── data.rs            # `csv_profile`, over a workspace CSV or TSV
    │   ├── data_env.rs        # What data tools and scanners are on PATH; a sentence for a prompt, nothing run
    │   ├── pdf.rs             # `pdf_read`: bounded text from chosen pages; `pdf_write`: a paginated A4 PDF
    │   ├── permissions/       # The approval classes: `classes.rs` holds `CLASS_TABLE` and `VERBS`
    │   ├── tool_pack.rs       # The tool packs: which native tools each role is given; `mount_tool`
    │   ├── delegate.rs + delegate/  # `delegate_task`: the background subagent pool, briefed runs, its roles and their skills
    │   ├── decide.rs + decide/  # `decide`: a decision weighed in the memory file, one action at a time
    │   ├── host_audit.rs + host_audit/  # `host_audit`: this machine read layer by layer, read-only, one layer a file
    │   └── tests_workflow.rs  # End-to-end RAII sandbox integration tests across the tool suite
    ├── tui.rs                 # `InlineTui`: fixed inline viewport, bottom-anchored window, `insert_before` scrollback
    └── tui/
        ├── boot.rs            # Wordmark splash (static resolves into the logo) & welcome card
        ├── chrome.rs          # Input box borders, queued-prompt rows, & the one status line
        ├── composer.rs        # Modal Vim (`Insert`/`Normal`/`Command`) + Readline multiline editor
        ├── deck.rs            # The status deck over the input box: what the agent is doing, and the context gauge
        ├── mascot.rs          # Ember, the salamander on the window's top rule: a half-block sprite, her crest the status light
        ├── render.rs          # Live region rows, Markdown, JSON/`LINE#HASH` formatters, & cell row wrapping
        ├── scrollback.rs      # Transcript blocks (`commit_*`): prompt, tool call, result, note, footer
        ├── game.rs            # A wargame in the transcript: the turn's table, the ask for a ruling, the lines that open and close a game
        ├── state.rs           # `Verbosity`, `TurnUiState`, and `StatusSnapshot` models
        ├── theme.rs           # One-accent slate palette, 1/8th-block bars, & the Markdown style sheet
        └── workbench/         # Tabs, command palette, ops drawer (`workbench.rs`) & per-tab transcript buffers
```
