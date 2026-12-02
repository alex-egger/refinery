# loop-engineering

`loop-engineering` is a recursive, self-improving code generation agent harness written in Rust (Edition 2024). It pairs a streaming multi-turn `rig` agent with an inline Ratatui terminal UI, external Model Context Protocol (MCP) servers, and a workspace-sandboxed `LINE#HASH` surgical editing toolkit.

---

## Build & Run

Use a Rust toolchain supported by the containing workspace (the crate uses Rust Edition 2024)

This package is a member of the **parent Rust workspace**. Clone and build the complete parent
repository rather than copying this directory as a standalone crate. Dependency versions and the
locked dependency graph are inherited from that workspace; do not generate a second package-local
`Cargo.lock`. CI and toolchain pinning must likewise live at the parent workspace root.
and a complete checkout, including the workspace `Cargo.lock`. From this package directory:

```bash
cp .env.toml.example .env.toml  # then add real credentials locally; never commit this file
cargo build --release --locked
cargo run --release --locked
```

Run `cargo run --release --locked -- --help` for CLI usage. The normal launch enters the
interactive TUI; the `swarm` subcommand provides the short-lived JSON control facade documented
below. A provider credential is required for model-backed turns, not for offline tests or
headless inspection.

### Release verification gate

A release candidate must pass all of the following from a clean checkout, followed by the gated
live smoke test in [docs/RSI_HANDOFF.md](docs/RSI_HANDOFF.md):

```bash
cargo fmt --check
cargo check --all-targets --locked
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked
```

With `just` installed, `just verify` runs the first four checks and `just release` additionally
builds the locked release binary.

The source fingerprint is deterministic drift detection, not a cryptographic integrity or
anti-tamper boundary. Production operation still requires the path, secret, scope, clean-host,
and human-review guards described below.

---


## Architecture & Module Map

```text
src/
├── main.rs                    # Binary entry point (`ExitCode` error reporting)
├── lib.rs                     # Crate root (`Result<T>`, `AnyError`, `loop_v1`)
├── system.md                  # Embedded system prompt guiding self-improvement & tool workflow
└── loop_v1/
    ├── agent.rs               # Interactive Tokio `select!` loop, prompt queue, TUI frame driver & bounded shutdown
    ├── build_info.rs             # Build/current Git and source provenance, drift truth table
    ├── build_info/               # Std-only deterministic FNV-1a collector shared with build.rs
    ├── agent/
    │   ├── commands.rs        # Slash/:ex dispatcher (help, status, model, budget, tasks, swarm, …)
    │   ├── commands/          # Command handlers: budget, compaction, help, parsing, status, summary, tasks
    │   ├── turn.rs            # Streaming multi-turn state machine with `429` backoff & step recovery
    │   ├── turn/              # Stream, rate-limit and tool-step recovery helpers
    │   ├── prune.rs           # Tombstoning/compaction of stale tool output and context budgets
    │   ├── swarm_commands.rs  # TUI adapters for `/swarm`, `/convoy`, `/refinery`, `/escalations`, `/worktrees`
    │   ├── swarm_jobs.rs      # Async background TUI jobs (dispatch/refinery), handles & bounded drain shutdown
    │   ├── events.rs          # Subagent/swarm completion notifications in scrollback
    │   └── session.rs         # Session token/cost summary
    ├── budget.rs              # Turn/session token & USD caps and subagent turn budgeting
    ├── dotenv.rs              # Real `.env.toml` discovery (never `*.example`) + typed config
    ├── llm_retry.rs           # `serde` provider error classification & `429`/`5xx` exponential backoff (`llm_retry/` helpers)
    ├── mcp.rs                 # Concurrent MCP child-process bootstrap with bounded startup timeouts
    ├── model.rs               # `ModelSpec` presets, `rig::Agent` builder, and token/USD accounting
    ├── headless.rs            # Thin short-lived CLI facade (`loop-engineering swarm`) for offline/status ops
    ├── headless/              # Headless execution handlers and split test suite (offline status, config, creation)
    ├── swarm.rs               # Gas Town-style orchestration: Mayor → Rig Lead → Convoy Lead → Polecat/Scout
    ├── swarm/
    │   ├── types.rs           # Roles, aliases, depth limits, `SwarmConfig`, `OrchestratorMode`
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
    ├── tools.rs               # `ToolRegistry` mounting 24 native workspace tools + dynamic MCP tools
    ├── tools/
    │   ├── workspace.rs       # Canonical sandboxing, `LineAnchor`/`LineHash`, & `VerificationTracker`
    │   ├── fs_read.rs         # `read_directory` and `read_file` (`ranges`, `tail`, `symbol`)
    │   ├── outline.rs         # `file_outline` (imports, `[#[attr]]` anchors, code & Markdown spans)
    │   ├── grep.rs            # `grep` (regex search with merged context windows)
    │   ├── diff.rs            # `workspace_diff` (pure-Rust LCS unified diff & git diff inspector)
    │   ├── fs_write.rs        # `patch_lines` (`sub`/`append`/`compact`), `append_file`, `write_file`, `move_file`, `delete_file`
    │   ├── cargo.rs           # `cargo_verify`, `serde`-parsed `cargo_check`/`clippy`, `cargo_test`, `cargo_fmt`
    │   └── tests_workflow.rs  # End-to-end RAII sandbox integration tests across the tool suite
    ├── tui.rs                 # `InlineTui` (`Viewport::Inline` + `insert_before` scrollback commits)
    └── tui/
        ├── boot.rs            # Animated figure-8 (`∞`) startup screen & welcome banner card
        ├── chrome.rs          # Full-width top HUD header bar, framed composer box, & Vim statusline footer
        ├── composer.rs        # Modal Vim (`Insert`/`Normal`/`Command`) + Readline multiline editor
        ├── render.rs          # Markdown/JSON/`LINE#HASH` block formatters and cell row wrapping
        ├── state.rs           # `Verbosity`, `TurnUiState`, and `StatusSnapshot` models
        └── theme.rs           # TrueColor cyber-slate palette, wave gradients, and 1/8th-block bars
```

---

## Configuration (`.env.toml`)

At startup, `Env::new()` searches the current directory and up to 7 ancestor levels for `.env.toml` before entering raw terminal mode:

```toml
# Model provider credentials (keys are matched case-insensitively)
personal = "sk-..."
or_url = "https://openrouter.ai/api/v1"

# Optional typed session defaults
model = "kimi"        # "kimi", "glm", "cheap", or any "provider/model-id"
verbosity = "verbose"  # "verbose", "full", or "compact"
```

> **Secret-safe handoff**: copy `.env.toml.example` to a local, gitignored `.env.toml` and fill in real
> values there. Discovery deliberately ignores `*.example` / `*.sample` / `*.template` files, and the
> workspace sandbox blocks tool access to real credential files. See [docs/SWARM_RUNBOOK.md](docs/SWARM_RUNBOOK.md)
> for operator procedures and [docs/RSI_HANDOFF.md](docs/RSI_HANDOFF.md) for the extension workflow.
---

## Native Tool Suite & `LINE#HASH` Protocol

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
   - **Automatic Verification Gate**: Mutations to `.rs` / `Cargo.toml` files mark the workspace unverified (surfaced in tool outputs and the TUI header bar) and automatically trigger a verification pass if a turn concludes with unverified build edits.
5. **Context Window & Token Optimization**:
   - **Intelligent Tombstoning (`agent/prune.rs`)**: Automatically prunes stale/superseded `read_file` outputs when files are read or modified again, tombstones failed edit traces once resolved by a subsequent successful edit, and compacts stale `grep` searches to prevent dead-weight context.
   - **Minimized Tool Schemas**: Stripped redundant prompt boilerplate from all 24 native tools to save thousands of tokens on every LLM turn.
   - **Opt-in lazy MCP**: Set `[mcp] lazy = true` to start with no MCP processes or schemas, then run `/mcp discover [server|*]` at a safe turn boundary. Discovery reuses real server schemas, merges them deterministically, and rebuilds the active agent; eager startup remains the compatibility default.
   - **Bounded model I/O**: `read_file` and `file_outline` cap batches at 12 targets, `grep(compact=true)` returns reusable `LINE#HASH` anchors, narrow `code_context` defaults to definitions, and patch previews return only fresh changed-line anchors.
   - **Revision-aware edits**: `read_file` exposes a full-content `rev`; `patch_lines(expected_rev=...)` rejects stale source before writing and reports old→new revisions, including rollback identity. Successful full verification records `source_rev`; integration status compares it with current source and reports `current`, `stale`, `pending`, or `unrecorded`.
   - **Checkpoint provenance**: complete checkpoints record the source fingerprint from captured bytes; list/diff reports current matches when known, while partial or legacy checkpoints remain explicitly unknown.
   - **Compact delivery state**: `swarm_orchestrate(action=status)` distinguishes dirty host work from landed commits. Convoy/worktree and delegation `status`/`list` reads are compact by default; completed delegation `result` reads are full by default, with explicit `summary_only=true` available.
   - **Build/source provenance**: `swarm_orchestrate(action=status)` includes a `build` object and `/status` shows the same comparison interactively. A shared std-only FNV-1a collector hashes sorted relative source files/embedded assets (including non-Rust assets) and Cargo build manifests, never docs, operator `prompt.txt`, credentials, Git metadata, timestamps, or absolute paths. `source_drift` requires restart; source-identical `head_drift` does not; unavailable comparisons remain `unverified` rather than false certainty.
   - **Safe host landing**: after an explicit user request, root-only `commit_host_patch` runs full verification, saves a full checkpoint, rechecks the verified source fingerprint immediately before commit, and commits only the active workspace without stashing or resetting unrelated state.
   - **Subagent usage visibility**: JSON and text reports expose resolved role/model, prompt/completion/cached tokens, provider-cost availability, turns, and budget stop reasons. New delegations default to concise summaries; `delegate_task(action=result)` retrieves full output by default, while `summary_only=true` requests a compact result.

---

## Swarm Orchestration (Git-native)

The `swarm_orchestrate` tool (and its TUI shortcuts) create dependency-aware Convoy DAGs, dispatch
dependency-ready/path-disjoint waves into isolated `.loop-worktrees` on `loop/task-*` branches, and
land verified batches through the Refinery onto the host branch. State is durable in
`<git-common-dir>/loop/convoys.json`; the Refinery journals progress in `refinery.json`. Stale worker
callbacks are rejected by `(attempt, subagent_id)` fences, and cancelled/failed branches are preserved.

| TUI shortcut | Tool payload | Purpose |
| :--- | :--- | :--- |
| `/swarm status` / `/swarm mode mayor` | `action:"config"` | Inspect or set mode, depth, witness, auto-worktree, auto-refinery |
| `/swarm scheduler [ID]` / `/swarm pause ID` / `/swarm resume ID` | `action:"scheduler"` | Supervisor status, pause, and resume/start per Convoy |
| `/convoy new {…}` / `/convoy formula …` | `action:"create"` / `"formula"` | Create a DAG of atomic tasks (role, `touch_paths`, `acceptance_filter`) |
| `/convoy list` / `/convoy show ID` | `action:"list"` / `"show"` | Inspect Convoy DAG and task states |

**One Swarm foundation:** optional task contracts and autonomy envelopes persist in v1-compatible Convoy snapshots. Launch-time inheritance caps depth, turns, delegation, and write scope; deterministic tool packs remove orchestration tools when forbidden. Bounded task packets carry contract/dependency context, while structured worker results keep raw prose out of downstream prompts. Blocked workers escalate without advancing the DAG, and deduplicated `worker_report`/`landed` receipts distinguish worker commits from verified host fast-forwards. See [docs/ONE_SWARM_FOUNDATION.md](docs/ONE_SWARM_FOUNDATION.md) for the JSON contract, exact semantics, and remaining roadmap boundaries.
| `/convoy dispatch ID` | `action:"dispatch"` | Launch the next dependency-ready, path-disjoint wave |
| `/refinery ID [--no-prune]` | `action:"refinery"` | Verify, run acceptance filters, fast-forward host, prune clean worktrees |
| `/escalations [all]` / `/escalations resolve ID [--requeue] …` | `action:"escalations"` / `"resolve_escalation"` | Review and resolve blockers |
| `/worktrees` | `action:"worktrees"` / `"health"` | Inspect managed worktrees and Convoy persistence health |

**Supervised autonomous operation:** Automatic wave advancement and Refinery progression are event-driven and serialized per Convoy under an in-memory advancement lock (`src/loop_v1/swarm/runtime/scheduler.rs`). Operators and orchestrators govern execution via `/swarm scheduler [ID]`, `/swarm pause ID`, and `/swarm resume ID` (alias `/swarm start ID`) or `action: "scheduler"` (`scheduler_action: "status" | "pause" | "resume" | "start"`). Pausing halts new automatic claims and automatic Refinery starts for that Convoy while allowing in-flight Polecat workers to finish; manual Refinery (`/refinery ID` or `action: "refinery"`) remains available. Resuming or manually dispatching (`/convoy dispatch ID`) drives ready work. Supervisor state is strictly process-local in memory per Convoy—there is no durable pause state, no SQL database, and no standalone daemon. On harness restart, tasks left running are requeued to pending and must be explicitly dispatched or resumed; there is no automatic startup scan.

See [docs/SWARM_RUNBOOK.md](docs/SWARM_RUNBOOK.md) for roles, retry fencing, supervisor controls, recovery commands, and safety rules.

### ProofPatch: verified change contracts and RSI benchmarks

ProofPatch compiles a narrow TOML change contract into a real Convoy, runs it in an isolated worktree through `/proofpatch run <spec.toml>`, and emits conservative evidence. With the default `allow_host_commit = false`, completion waits for explicit `/refinery <convoy-id>` approval; worker completion is never reported as verified landing.

```bash
cargo run --locked -- proofpatch compile benchmarks/proofpatch/minimal.toml
cargo run --locked -- proofpatch bench benchmarks/proofpatch/suite.toml
just proofpatch-bench
```

The deterministic contract suite exercises schema rejection, manual-versus-automatic landing policy, evidence binding, and regression expectations without providers or credentials. It is the RSI foundation, not yet an agent/model quality benchmark. See [docs/PROOFPATCH.md](docs/PROOFPATCH.md) for the contract, evidence truth table, CLI, and roadmap.
### Loop Lab: agent-backed engineering benchmarks

Loop Lab runs candidate prompts, models, or harness builds against immutable failing-code fixtures. It independently checks initial failure, final acceptance, and changed-file scope, then saves patches, logs, telemetry, and cost evidence under `target/loop-lab/`.

```bash
just lab-test   # deterministic, no provider or credentials
just lab-smoke  # two provider-backed trials; uses the cheap candidate ceiling
loop-engineering lab run benchmarks/loop-lab/suite.toml --candidate benchmarks/loop-lab/cheap.toml
loop-engineering lab compare baseline.json candidate.json --max-cost-increase-percent 10
```

Comparisons bind suite, fixture, and executor identity, fail on verified-rate regressions or scope violations, and fail closed when an enforced cost comparison lacks provider-reported cost. See [docs/LOOP_LAB.md](docs/LOOP_LAB.md) for artifacts, evidence semantics, safety boundaries, and current limitations.


### Headless JSON Control Facade (`loop-engineering swarm`)

For automation, CI, and external scripting, `loop-engineering` provides a thin, short-lived headless JSON control facade:

```bash
# Direct JSON argument
loop-engineering swarm '{"action": "list"}'
loop-engineering swarm '{"action": "health"}'
loop-engineering swarm '{"action": "show", "convoy_id": "convoy-1"}'
loop-engineering swarm '{"action": "status"}'   # includes build/source provenance

# Read JSON payload from stdin
cat request.json | loop-engineering swarm -
echo '{"action": "formulas"}' | loop-engineering swarm -
```

#### Output Contract
- **stdout**: Contains exactly one machine-readable JSON value (success payload or structured error) and zero chatter.
- **stderr**: Receives operational diagnostics, warnings, and human-readable error summaries.
- **Exit code**: `0` on success; non-zero (`1`) on invalid arguments, JSON syntax errors, unsupported actions, or execution failure.
- **No-arg invocation**: Running `loop-engineering` without arguments preserves normal, fast interactive TUI startup.

#### Safe Short-Lived Operations
The headless CLI permits operations that are meaningful in a short-lived process:
- `list`: Inspect all Convoys and task states.
- `show`: Inspect a single Convoy by `convoy_id`.
- `status`: Inspect integration state plus build/current Git and source provenance.
- `health`: Persistence status (durability, snapshot path, write counters, last error).
- `escalations`: Inspect unresolved (or all) task escalations.
- `worktrees`: Inspect managed `.loop-worktrees` worktrees.
- `config`: Inspect an offline, process-local configuration snapshot. Headless updates
  affect only that invocation and cannot inspect or modify a live TUI session.
- `scheduler`: Inspect offline Convoy task status after normal repository/store
  initialization. This cannot observe a live TUI session's process-local pause state.
- `formulas`: Enumerate built-in workflow templates.
- `create` (`dispatch: false`): Create a Convoy DAG offline in the persistent store.
- `formula` (`dispatch: false`): Expand a formula into a Convoy offline without launching workers.

#### Lifecycle Limits & Rejected Actions
A short-lived process cannot sustain background workers. Actions requiring a live runtime are explicitly rejected with a structured JSON error (`"requires_live_runtime": true`):
- `dispatch`: Requires the interactive or long-lived host to orchestrate background worker tasks.
- `refinery`: Requires the live host to perform multi-branch test-flight verification, merge bisects, and fast-forwards.
- `resolve` / `resolve_escalation`: Requires the live host to resume and dispatch tasks.
- Live supervisor controls (`pause` / `resume` / `start`): Require a live runtime to steer active background execution loops.
- `create` / `formula` without `dispatch: false`: Defaults to immediate dispatch, which requires a live runtime. Pass `"dispatch": false` for offline Convoy staging.


## LLM Request Resilience & `429` Rate-Limit Recovery

- **Structured `serde` Error Classification (`llm_retry.rs`)**: Unwraps nested OpenRouter, OpenAI, Gemini, and Anthropic JSON error envelopes into actionable categories (`RateLimited` `429`, `ProviderOverloaded` `5xx`/`529`, `NetworkTransient`, `ContextLengthExceeded` `413`, `AuthInvalid` `401`/`403`, `InsufficientCredits` `402`) with `💡 tip:` remediation advice.
- **Automatic `429` Backoff Sleeps + Step Recovery (`agent/turn.rs`)**: Honors `Retry-After`, `X-RateLimit-Reset*` (epoch, seconds, `ms`, or compound `1m12.5s`), and inline `"retry in Xs"` hints with jittered exponential backoff (up to 6 retries for `429`, 4 for `5xx`/network). Renders a live animated countdown bar in the TUI (`Alt+R` or `:retry` to retry immediately; `Esc`/`Ctrl+C` to cancel) and resumes multi-turn tool chains from the last completed tool result without re-running finished edits.
- **Adaptive Burst Pacing & 90s Stream Watchdog**: Automatically smooths back-to-back request bursts after a `429` (`AdaptiveRatePacer`) and interrupts/retries silently stalled HTTP/SSE streams after 90 seconds of inactivity.

---

## Interactive TUI, Modal Vim Controls & Commands

The inline viewport renders a full-width **Top HUD Header Bar** (workspace, active model, tool count, messages, tokens & USD spend), a mode-colored **Framed Composer**, and a **Bottom Lualine/Vim Statusline Footer** (`INSERT` / `NORMAL` / `COMMAND` pill, live pending chord `2d…`, contextual shortcuts, verbosity, and `Ln:Col` cursor coordinates).

### Concurrent tabs (Workbench)

Independent interactive sessions run concurrently in one harness. Each tab owns its
conversation history, streaming/queued turns, prompt draft, token/USD accounting, and
verification scope; a turn in one tab does not block turns in another. Running, queued,
and unread markers are tracked per tab in the header, and background-tab completions
are surfaced without stealing the active view. Cancelling a turn always uses the scope
of the tab that started it, even when other tabs have turns running.

| Tab command | Alias / key | Purpose |
| :--- | :--- | :--- |
| `/tab new [title]` | `/tabnew`, `Ctrl+T` | Create an independent tab (optionally titled) |
| `/tab switch <id>` · `/tabnext` · `/tabprev` | `/tabselect <id>`, `Ctrl+Tab` / `Ctrl+Shift+Tab`, `gt` / `gT` (Normal) | Switch active tab |
| `/tab rename <title>` | `/tabrename <title>` | Rename the active tab |
| `/tabs` · `/tab list` | `F2` palette | List tabs with running/queued/draft/unread state |
| `/tabclose [id]` | `/tab close [id]` | Close an idle tab by id (defaults to active); refuses if it still owns turns, queued prompts, subagents or swarm jobs |

### Modal Keybindings

| Mode / Key | Action |
| :--- | :--- |
| **`Insert` Mode** (default) | Steady bar cursor; type directly with Readline shortcuts (`Ctrl+A/E/U/K/W`) |
| `Esc` / `Ctrl+[` | Switch from `Insert`/`Command` → `Normal` mode; in `Normal`, cancel pending chord or active stream |
| `Alt+R` (or `:retry`) | Skip an active `429` / transient backoff sleep and retry immediately |
| `Enter` | Submit prompt from `Insert` or `Normal` (queues prompt if a turn is streaming) |
| `Alt+Enter` / `Shift+Enter` / `Ctrl+J` | Insert newline in composer |
| `Ctrl+P` / `Ctrl+N` or `↑` / `↓` | Navigate prompt history (stashes unsent draft) or move across lines |
| **`Normal` Mode** (`Esc`) | Steady block cursor; supports numeric counts (`2dd`, `3w`, `5j`) |
| `h` `j` `k` `l` · `w` `b` `e` · `0` `^` `$` | Character, line, word, and line-boundary motions |
| `gg` / `G` · `%` · `f` `F` `t` `T` | Buffer start/end, matching bracket jump, and character find/till motions |
| `i` `I` `a` `A` `o` `O` | Enter `Insert` mode at cursor, line start/end, or open newline below/above |
| `dd` `dw` `d$` `D` · `cc` `cw` `C` `s` `S` | Linewise & motion-scoped delete / change operators (into yank register) |
| `x` `X` · `r<ch>` · `~` · `J` | Delete char, replace char, toggle case, or join lines |
| `yy` `Y` `yw` · `p` `P` | Yank lines/motions and paste after/before cursor |
| `u` / `Ctrl+R` | Multi-step undo / redo |
| `:` | Enter **Ex Command Mode** (`:q`, `:w`, `:d`, `:help`, `:tools`, `:v`, `:model`, `:c`, `:clear`) without losing an unsent draft |
| `ZZ` / `ZQ` · `Ctrl+C` | Submit-or-exit / quit immediately · Global interrupt (cancel stream, clear draft, or exit) |

### Slash & `:ex` Commands

| Command | Ex Alias | Description |
| :--- | :--- | :--- |
| `/help` (`/h`, `/?`) | `:h`, `:help` | Show commands and Vim/Readline keybindings |
| `/model [kimi\|glm\|cheap\|<id>]` | `:m`, `:model` | View or switch active model preset / custom model ID live |
| `/v [verbose\|full\|compact]` | `:v` | Cycle or set reasoning & tool output verbosity |
| `/tools` | `:tools`, `:ls` | List connected MCP servers (with counts) and all registered tools |
| `/status` | — | Compare build/current Git revisions and source fingerprints; show whether restart is required |
| `/mcp [status]`, `/mcp discover [server\|*]` | `:mcp` | Inspect or incrementally discover MCP servers and refresh active tool schemas |
| `/s [raw]` (`/p`) | `:s`, `:history` | Inspect conversation history summary (`:s raw` for full `Debug` dump) |
| `/c` (`/compact`) | `:c`, `:compact` | Compact history to recent turns aligned cleanly to a user turn boundary |
| `/context` (`/tokens`) | — | Inspect context tokens, system prompt & tool schema costs, message distribution, tombstone/folded counts, largest contributors, and watermark limits |
| `/tab new [title]` · `/tab switch <id>` · `/tabs` · `/tabclose [id]` | — | Create, switch, list, and safely close concurrent tabs (see above) |
| `/clear` (`/reset`) | `:clear` | Clear conversation history (`:d` clears only the composer draft) |
| `/swarm` · `/convoy` · `/refinery` | — | Configure swarms, inspect/pause/resume per-Convoy supervisor, create/inspect/dispatch Convoys, run the Refinery |
| `/escalations` · `/worktrees` | — | Review blockers and managed Git worktrees (`/worktrees prune` is Mayor-only) |
| `/tasks [cancel <id>]` (`:tasks`) | — | List or cancel delegated subagents |

| `/q` (`/quit`, `/exit`) | `:q`, `ZQ` | Exit the harness and print session token/cost summary |

---

## Documentation

- [Swarm Operator Runbook](docs/SWARM_RUNBOOK.md) — clean-host prerequisites, roles, DAG dispatch, retry fencing, escalation, persistence/Refinery recovery, shutdown.
- [RSI Handoff](docs/RSI_HANDOFF.md) — module map, extension + verification workflow, atomic subagent ownership, live smoke test gate, invariants and limitations.
- [.env.toml.example](.env.toml.example) — placeholder-only configuration template (copy to a gitignored `.env.toml`).

## Development

```bash
cargo fmt --check
cargo check --all-targets --locked
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked
```
