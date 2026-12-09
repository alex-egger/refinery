# Architecture & module map

Where the code lives. refinery is four crates, and the arrows point one way, down: the
application at the root depends on the three crates below it, the tools crate depends on the
memory crate, and the memory and the tools crates depend on the base. The base depends on
nothing here. Each layer knows its own files and the public surface of the crates below it,
and nothing else.

```text
src/                            # the application (`refinery`): the agent, the terminal, the swarm, the engines, the catalog
├── main.rs                     # Binary entry point (`ExitCode` error reporting)
├── lib.rs                      # Crate root (`Result<T>`, `AnyError`, from the base); the module map and the aliases of the memory and tools crates
├── system.md                   # Embedded system prompt guiding self-improvement & tool workflow
├── local_system.md             # The short prompt of the model on this machine: seven tools, pictures, a result is answered
├── mayor_system.md             # The Mayor-mode orchestrator contract
├── agent.rs                    # Interactive Tokio `select!` loop, prompt queue, TUI frame driver & bounded shutdown
├── agent/
│   ├── boot.rs                 # Building the loop from the environment: budget, MCP servers, memory, the chat server, the first agent
│   ├── commands.rs             # Slash/:ex dispatcher (help, status, model, budget, tasks, swarm, …)
│   ├── commands/               # Command handlers: ach, audit, budget, compaction/, decide, dossier/, game, help, memory, mode, models, parsing, paste, permissions, redteam, skills, sources, status, summary, tasks, wargame, watch
│   ├── event_loop.rs           # The session loop's arms: MCP toggles, skill rebuilds, the watch tick
│   ├── turn.rs + turn/         # Streaming multi-turn state machine with `429` backoff & step recovery (`stream.rs`)
│   ├── prune.rs + prune/       # Tombstoning/compaction of stale tool output and context budgets (engine, protection, render, stats)
│   ├── dispatch.rs             # Command dispatch: workbench verbs first, then the slash-command handler
│   ├── submit.rs               # Starting, cancelling and retrying turns, and the queue that feeds them
│   ├── poll.rs                 # Polling the running turns and handling what comes back from a stream
│   ├── turns.rs                # The turns a session is running, and the scope each belongs to
│   ├── context.rs              # Context-window watermark enforcement between turns
│   ├── context_estimate.rs     # Honest local context token accounting: prompt, tool schemas, history
│   ├── verification.rs         # The dirty-edit verification gate
│   ├── completion_feed.rs      # What `@` and `$ ` offer: the workspace's files, read on a background thread
│   ├── swarm_commands.rs       # TUI adapters for `/swarm`, `/convoy`, `/refinery`, `/escalations`, `/worktrees`
│   ├── swarm_jobs.rs           # Async background TUI jobs (dispatch/refinery), handles & bounded drain shutdown
│   ├── events.rs               # Subagent/swarm completion notifications in scrollback
│   ├── notify.rs               # Routing a background subagent's notification to the tab that owns it
│   ├── draw.rs                 # Drawing the active session's frame
│   ├── workbench_sync.rs       # Keeping the TUI's workbench tabs and the session state in step
│   ├── mode.rs                 # The mode a tab answers in (`/build`, `/design`): the paragraph in front of every prompt it sends
│   └── session.rs              # Session token/cost summary, and the scope a briefed run is spawned under
├── budget.rs + budget/         # The budgets in action: the enforcement hook, the limits, the notices (the configuration is the base's)
├── catalog.rs                  # Which tools exist, and which a session, a model or a role is offered; the one list of the native tools
├── catalog/
│   ├── profiles.rs             # Intersection-only native tool ceilings for model presets
│   ├── root_set.rs             # The Standard and Mayor ceilings, and the root allowlists
│   ├── tool_pack.rs + tool_pack/  # The deterministic compiler of a role and a depth into tool names
│   └── tool_registry.rs        # The running `ToolRegistry`: its MCP connections, and the workspace status helpers
├── clipboard.rs                # An image from the system clipboard, as a part of the next prompt
├── decide.rs + decide/         # `/decide`: the draft, challenge and score leaves (`leaves.rs`), the report, the slug; the `decide` tool is `tool.rs` + `tool/`
├── cli.rs                      # The command line: the states the UI opens in, their flags, the commands that keep their parsers, completions
├── headless.rs + headless/     # Thin short-lived CLI facade (`refinery swarm --headless`) and its split test suite
├── image/
│   ├── mod.rs                  # Which engine draws, and the plan
│   ├── local.rs                # SD-Turbo on this machine, through stable-diffusion.cpp
│   ├── cloud.rs                # The provider's image model over the OpenAI Images API
│   ├── fetch.rs                # Pinned, resumable downloads
│   ├── generate.rs             # The `image_gen` tool: a PNG drawn into the workspace
│   └── read.rs + read/         # The `image_read` tool: what a workspace picture shows (`provider.rs`: the session's model as the reader)
├── local.rs                    # The chat model on this machine for a session with no key, served by mistral.rs from its pinned file; the vision model the same way, a port above
├── vision.rs                   # The vision model on this machine: its server, started at the first picture, and what it says of one
├── loop_lab.rs + loop_lab/     # Loop Lab: the schema (`model/`), the fixtures, the runner, the comparator, the CLI
├── mcp.rs + mcp/               # MCP: the hub that spawns the configured servers (`hub.rs`), the shared tool catalog (`catalog.rs`)
├── memory_cli.rs               # `refinery memory`: the notes, the ledger and the sources, from a shell (the store is the memory crate's)
├── mentions.rs                 # `@path` expansion into a prompt, and the `$ ` shell line
├── model.rs                    # Model client construction and token/spend accounting
├── models.rs                   # The models this machine can run, pinned file by file: which are here, which were chosen, putting one on and taking it off
├── prompt_invariant.rs         # The guard: a prompt names only tools the configuration that ships it exposes
├── proofpatch.rs + proofpatch/  # ProofPatch: the contracts (`spec.rs`), the CLI, the evidence projection, the benches
├── redteam.rs + redteam/       # `/redteam`: the stances (`stance.rs`), the target, the job, the report and its card
├── skills.rs + skills/         # Skills: the built-ins (`builtin.rs`), discovery, the file, the prompt index, the `skill` tool
├── swarm.rs                    # Gas Town-style orchestration: Mayor → Rig Lead → Convoy Lead → Polecat/Scout
├── swarm/
│   ├── types.rs                # The swarm's own types (the roles are the base's, re-exported)
│   ├── config.rs               # The live `SwarmConfig` snapshot, read and written
│   ├── contract.rs             # Persisted task contracts, autonomy envelopes, evidence receipts
│   ├── convoy.rs + convoy/     # DAG validation, wave claiming, generation-fenced task state, escalations
│   ├── delegate.rs + delegate/  # `delegate_task`: the background subagent pool (`tool.rs`), the runner, the specs, the records
│   ├── escalate.rs             # Worker `escalate_blocker` tool & structured escalation records
│   ├── formulas.rs             # Built-in Convoy templates (`recon-plan-execute`, …)
│   ├── host_patch.rs           # `commit_host_patch`: the root-only verified host commit
│   ├── orchestrate*.rs + orchestrate/  # `swarm_orchestrate` schema, args, dispatch, health gate, rendering
│   ├── persistence/            # `.git/loop/convoys.json` atomic snapshots, repo lock, crash recovery
│   ├── prompts.rs              # Orchestrator/role system prompts and allowlists
│   ├── refinery/               # Verified merge queue, journaling, bisection, host fast-forward
│   ├── refinery_guards/        # Clean-host, acceptance-filter, and backup-ref preservation guards
│   ├── runtime/                # Per-Convoy supervisor (`scheduler.rs`, `control.rs`), wave dispatch, completion, refinery retries
│   ├── task_packet.rs          # The deterministic compiler of a task's packet and context manifest
│   ├── tool_exposure.rs        # The context & tool exposure compiler: pure policy intersection, MCP narrowing
│   ├── witness.rs              # Deterministic stall/loop detection for subagents
│   ├── worker_result.rs        # Bounded structured result capture from delegated workers
│   └── worktree/               # `.loop-worktrees` provisioning, commit, listing, guarded prune
├── tui.rs                      # `InlineTui`: fixed inline viewport, bottom-anchored window, `insert_before` scrollback
├── tui/
│   ├── boot.rs + boot/         # Wordmark splash (static resolves into the logo), a row per download, & welcome card
│   ├── first_run.rs            # The screen that asks which models to fetch when there is none on the machine
│   ├── chrome.rs + chrome/     # Input box borders, queued-prompt rows, the one status line, the tab rule
│   ├── composer.rs + composer/  # Modal Vim (`Insert`/`Normal`/`Command`) + Readline multiline editor
│   ├── deck.rs                 # The status deck over the input box: what the agent is doing, how far a download has got, and the context gauge
│   ├── mascot.rs               # The factory on the window's top rule: a half-block sprite of the works, its door the status light
│   ├── render.rs + render/     # Live region rows, Markdown, JSON/`LINE#HASH` formatters, & cell row wrapping
│   ├── scrollback.rs           # Transcript blocks (`commit_*`): prompt, tool call, result, note, footer
│   ├── game.rs                 # A wargame in the transcript: the turn's table, the ask for a ruling, the lines that open and close a game
│   ├── state.rs                # `Verbosity`, `TurnUiState`, and `StatusSnapshot` models
│   ├── theme.rs                # One-accent palette, the factory's own colours, 1/8th-block bars, & the Markdown style sheet
│   ├── layout.rs               # Pure geometry for one frame of the inline viewport
│   └── workbench/ + workbench.rs  # Tabs, command palette, ops drawer & per-tab transcript buffers
└── wargame.rs + wargame/       # The matrix game: `scenario.rs`, `briefing.rs`, `engine/` (the state machine, the ruling parser, a side's run, the white cell, the after-action leaf), `tabs.rs`, `tools.rs`, `log.rs`, `cli.rs`

crates/base/                    # refinery-base: paths, keys, configuration, build provenance, retries, the model presets, the roles, the class of a tool
├── build.rs                    # The base crate's build script: the build's Git identity and source fingerprint
└── src/
    ├── lib.rs                  # Crate root: `Result`, `AnyError`, `install_tls_provider`, and the module list
    ├── paths.rs                # Canonical paths that other programs can read
    ├── keys.rs                 # The keys a lookup can use, for this run
    ├── workspace.rs            # The workspace root a tool resolves its paths against (`WORKSPACE_ROOT`)
    ├── cache_dir.rs            # Where this machine keeps refinery's cache
    ├── dotenv.rs + dotenv/     # The typed configuration (`config.rs`), and where it is read from and assembled (`load/`)
    ├── json.rs                 # The length of a value as JSON sees it, counted without building the string
    ├── base64.rs               # Standard base64, the form an image takes in and out of a prompt or an API
    ├── zip.rs                  # The least of the zip format: unpacks the image engine's release archive
    ├── build_info.rs + build_info/fingerprint.rs # Build-time and on-demand source provenance, and the FNV-1a fingerprint of its inputs
    ├── llm_retry.rs + llm_retry/ # Provider error classification (`classify.rs`) and the adaptive `429` pacer (`pacer.rs`)
    ├── dates.rs                # Dates as sources write them, read without a calendar library
    ├── model_spec.rs           # The model presets: the well-known models, their aliases, and what a config's `model` reads
    ├── usage.rs                # The usage a completed turn reports, and how it adds up over a session
    ├── budget.rs + budget/     # The budget's configuration (`config.rs`) and the accounting of a session's spend (`accounting.rs`)
    ├── mcp.rs + mcp/spec.rs    # The declarative spec of an external stdio MCP server, and the servers connected at startup
    ├── compaction.rs           # Compaction modes, runtime configuration, and per-pass pruning options
    ├── verbosity.rs            # The verbosity modes: how much detail the transcript keeps
    ├── local.rs                # The addresses of the chat and vision servers on this machine
    ├── autonomy.rs             # The autonomy envelope a task hands its children, and its default
    ├── session.rs              # The tag of the interactive session an async task came from
    ├── tool_class.rs           # What each tool does to a workspace: its class (it reads, it changes files, it runs commands) and its verb
    └── roles.rs + roles/       # The role table: the specialists (`specialists.rs`), the launch parsing (`role_launch.rs`), the types (`types.rs`)

crates/memory/                  # refinery-memory: the notes, the ledger, the sources, the migrations, and the seven tools the model works them with
├── migrations/                 # The seven SQL files that make the tables, applied when the file opens
└── src/
    ├── lib.rs                  # Crate root: the store, and `MIGRATOR`, the one migrator
    ├── notes.rs                # The notes: what `remember` saves and `recall` finds
    ├── ledger.rs               # The ledger: what each model call took and what each tool call did, written from a hook
    ├── sources.rs              # The sources: what a tool fetched, kept as a dated snapshot with a number, its text in units
    ├── cite.rs                 # The citation check, with no model in it
    ├── watches.rs              # The watches and the items a run has seen: what makes a run know what is new
    ├── ach.rs                  # The analysis of competing hypotheses, in the file
    ├── dossier.rs + dossier/   # The dossier: entities a stored source states (`add.rs`), the relations (`link.rs`), the walks (`query.rs`)
    ├── decisions.rs + decisions/ # The decisions: opening (`open.rs`), the weighing (`weigh.rs`), the register (`register.rs`), the reads (`read.rs`)
    ├── games.rs                # The games: a played wargame's rows in the memory file
    ├── tools.rs                # `recall` and `remember`: the model's side of the notes
    └── source_tools.rs         # `source_search` and `source_open`: the model's side of the sources

crates/tools/                   # refinery-tools: sixty-one of the native tools, the approval broker, the permission hook
└── src/
    ├── lib.rs                  # The tool suite's root: the module list, and what the tools that reach the web share
    ├── workspace.rs + workspace/ # The canonical workspace: `anchors.rs` (`LINE#HASH`), `resolve.rs` (sandboxing, secret-path policy), `io.rs`, `glob.rs`, `scope.rs`, `policy.rs` (a task's tool policy), `context.rs`, `layout.rs` + `repo.rs` (the repository and its worktrees), `git.rs`, `verify.rs`, `target_dir.rs`
    ├── session.rs              # The stable workspace of a session, propagated across async boundaries
    ├── approval.rs             # Session-keyed, one-shot human approval for what a model does to a workspace
    ├── permissions.rs + permissions/ # What each tool does, and what the user has answered this run: `rules.rs`, `summary.rs`
    ├── fs_read.rs + fs_read/   # `read_directory` and `read_file` (`ranges.rs`)
    ├── fs_write.rs + fs_write/ # `patch_lines` (`patch/`), `append_file`, `write_file`, `create_directory`, `move_file`, `delete_file`
    ├── grep.rs + grep/         # `grep` (regex search with merged context windows)
    ├── diff.rs + diff/         # `workspace_diff` (pure-Rust LCS unified diff & git diff inspector)
    ├── outline.rs + outline/   # `file_outline` (imports, `[#[attr]]` anchors, code & Markdown spans)
    ├── find_symbol.rs          # `find_symbol`: one symbol by name, resolved to its file and span
    ├── code_context.rs + code_context/ # `code_context`: a narrow context for an edit (query, scope, plan, render)
    ├── refactor.rs             # `refactor_rename`: comment- and string-safe identifier rename across files
    ├── ast_query.rs + ast_query/ # `ast_query`: AST-aware Rust queries, signature extraction, validation
    ├── inspect_crate.rs + inspect_crate/ # `inspect_crate`: a dependency's source and symbols as the lockfile pins them
    ├── checkpoint.rs + checkpoint/ # `checkpoint_workspace`: save, restore, list, diff, provenance, undo
    ├── cargo.rs + cargo/       # `cargo_verify`, `serde`-parsed `cargo_check`/`clippy`, `cargo_test`, `cargo_fmt`, the diagnostics parser, the manifest fingerprints
    ├── shell.rs                # `shell`: one command, in its own process group, killed on its timeout
    ├── process_tree.rs         # Taking a whole process tree down when a command times out
    ├── http.rs                 # Bounded HTTP for the tools: one client, one timeout, one cap on what is read
    ├── xml.rs                  # Reading XML in one pass, the text of the elements named
    ├── web.rs + web/           # `web_fetch` kept as a source (`fetch.rs`), `docs_search`
    ├── search.rs + search/     # `web_search`: duckduckgo, wikipedia, arxiv, gdelt, brave, tavily
    ├── wayback.rs              # The Wayback Machine (`wayback_fetch`, `wayback_lookup`)
    ├── rss.rs                  # `feed_read`: an RSS or Atom feed, each item kept as a source
    ├── kept.rs                 # A published file kept for a day under the cache
    ├── watch.rs + watch/       # The watches (`run.rs`: one watch, or every due watch)
    ├── library.rs + library/   # The library (`add.rs`, `search.rs`, `xlsx.rs`)
    ├── data.rs                 # `csv_profile`, over a workspace CSV or TSV
    ├── data_env.rs             # What data tools and scanners are on PATH; a sentence for a prompt, nothing run
    ├── pdf.rs                  # `pdf_read`: bounded text from chosen pages; `pdf_write`: a paginated A4 PDF
    ├── osint.rs + osint/       # `dns_lookup`, `tls_cert`, `http_headers`: one answer each from a host
    ├── osint_lookup.rs + osint_lookup/ # `rdap_lookup`, `cert_history`, `host_profile`
    ├── ioc.rs + ioc/           # `ioc_extract`/`ioc_check`: the indicators a text names, and what the public sources publish
    ├── mail.rs                 # `email_headers`: what a mail's headers state
    ├── sanctions.rs + sanctions/ # `sanctions_check`: the OFAC SDN list and the UN consolidated list
    ├── advisory.rs + advisory/ # `advisory_lookup` (NVD, CISA KEV)
    ├── attack.rs + attack/     # `attack_lookup` (the ATT&CK STIX index)
    ├── public_record.rs + public_record/ # `contract_lookup`, `congress_search`, `govinfo_search`, `crs_search`, `edgar_filing`, `case_lookup`
    ├── country.rs + country/   # `country_profile`: the World Bank's indicators
    ├── datasheet.rs            # `datasheet_lookup`: a part's datasheet, read from its first page
    ├── spc.rs + spc/           # `spc_chart`: a control chart for one numeric column
    ├── sam.rs + sam/           # `sam_lookup`: SAM.gov's opportunities, registrations and exclusions, each call counted
    ├── feeds.rs + feeds/       # `flight_track`, `ship_track`: ADS-B and AIS
    ├── ach.rs + ach/           # The `ach` tool: the matrix scored in the file (actions, render, score)
    ├── host_audit.rs + host_audit/ # `host_audit`: this machine read layer by layer, read-only, one layer a file
    └── tests_workflow.rs       # End-to-end RAII sandbox integration tests across the tool suite
```
