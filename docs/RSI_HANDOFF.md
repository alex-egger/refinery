# RSI Handoff: extending `refinery` safely

This document is the handoff for the next recursive-self-improvement (RSI) agent. It maps the
code, defines the extension/verification loop, and states the invariants that must survive
future changes. Pair it with [SWARM_RUNBOOK.md](SWARM_RUNBOOK.md) for operator procedures.

---

## 1. Entry points and module map

```text
src/
├── main.rs                     # Binary entry (`ExitCode` error reporting)
├── lib.rs                      # Crate root (`Result<T>`, `AnyError`, `loop_v1`)
├── system.md                   # Embedded self-improvement system prompt
├── mayor_system.md             # Mayor-mode orchestrator contract
└── loop_v1/
    ├── loop_v1.rs / mod        # Module declarations and re-exports
    ├── agent.rs                # Tokio select! loop, concurrent tab turns, prompt queue, TUI frames, bounded shutdown
    ├── agent/
    │   ├── commands.rs         # Slash/:ex dispatcher and turn-safe compaction entry points
    │   ├── commands/           # budget, compaction, help, memory, parsing, permissions, skills, sources, watch, ach, dossier, redteam, decide, audit, wargame, game, summary, tasks, tests
    │   ├── turn.rs / turn/     # Streaming turn state machine, retry sleep, stream helpers
    │   ├── prune.rs            # Tombstoning, compaction modes, token budgets
    │   ├── event_loop.rs       # The session loop's arms: MCP toggles, skill rebuilds, the watch tick
    │   ├── swarm_commands.rs   # Async TUI adapters for swarm slash commands
    │   ├── swarm_jobs.rs       # Background TUI jobs (dispatch/refinery), handle pruning, bounded drain shutdown
    │   ├── events.rs           # Worker/swarm completion notifications
    │   ├── session.rs          # Session token/cost summary and the interactive session scope
    │   └── verification.rs     # Dirty-edit verification gate helpers
    ├── dotenv.rs / dotenv/     # Typed config (`config.rs`) and the key lookup order (`load.rs`); template rejection
    ├── budget.rs               # Turn/token/USD budgets and subagent limits
    ├── llm_retry.rs / pacer    # Error classification, backoff, post-429 pacing
    ├── mcp.rs                  # stdio MCP process bootstrap and shutdown
    ├── model.rs                # Model presets and rig agent builder
    ├── headless.rs / headless/ # Short-lived CLI facade (`refinery swarm`) and split test suite (offline status, config, creation)
    ├── skills.rs              # Skills: built-in, user, workspace; the index in the prompt and the `skill` tool
    ├── prompt_invariant.rs     # The guard: a shipped prompt may only name tools its reader can call
    ├── memory/                # One SQLite file: notes.rs, ledger.rs, sources.rs, cite.rs, watches.rs, ach.rs, dossier.rs, decisions.rs, games.rs, source_tools.rs, cli.rs
    ├── redteam.rs + redteam/   # `/redteam`: four stance leaves, a synthesis, the report and its card
    ├── decide.rs + decide/     # `/decide`: the draft, challenge and score leaves over the `decide` tool
    ├── wargame.rs / wargame/   # The matrix game: scenario.rs, briefing.rs, engine/ (machine, ruling, side, white_cell, after_action), tabs.rs (the game a tab holds, and its white-cell hand-off), tools.rs, log.rs, cli.rs
    ├── tools.rs                # ToolRegistry: 76 native tools + dynamic MCP tools; the one list is `ROOT_NATIVE_TOOL_NAMES` in `tools/registry.rs`
    ├── tools/
    │   ├── workspace.rs        # Canonical path sandbox, LINE#HASH, secret guard, verify flag
    │   ├── fs_read.rs / outline.rs / grep.rs / diff.rs / find_symbol.rs / inspect_crate.rs
    │   ├── fs_write.rs / refactor.rs / checkpoint.rs / ast_query.rs / code_context.rs
    │   ├── host_patch.rs       # Root-only verified/checkpointed host commit; fixed Git operations
    │   ├── cargo.rs            # cargo_check/clippy/test/fmt/verify with anchored diagnostics
    │   ├── delegate.rs + delegate/  # Background subagent pool, briefed runs, control, outcome, shutdown
    │   ├── decide.rs + decide/ # The `decide` tool: the weighing, the layout, and the watch a decision point became
    │   ├── host_audit.rs + host_audit/  # `host_audit`: this machine read layer by layer, read-only
    │   ├── tool_pack.rs        # Which native tools each role is given, by pack; `mount_tool`
    │   ├── permissions/        # The approval classes: `classes.rs` holds `CLASS_TABLE` and `VERBS`
    │   ├── web.rs + web/       # `web_fetch` (kept as a source) and `docs_search`
    │   ├── search.rs + search/ # `web_search`: duckduckgo, wikipedia, arxiv, gdelt, brave, tavily
    │   ├── wayback.rs / rss.rs / kept.rs  # The Wayback Machine; feeds; a published file kept a day
    │   ├── watch.rs + watch/   # The watches and their runs
    │   ├── library.rs + library/  # `library_add`, `library_search`, `xlsx_read`
    │   ├── ach.rs + ach/       # The competing-hypotheses matrix
    │   ├── osint.rs / osint_lookup.rs / ioc.rs / mail.rs / sanctions.rs  # The OSINT reads
    │   ├── public_record.rs + public_record/  # contract, congress, govinfo, crs, edgar, case
    │   ├── attack.rs + attack/ / advisory.rs + advisory/  # ATT&CK; NVD and CISA KEV
    │   ├── country.rs / datasheet.rs / spc.rs / sam.rs / feeds.rs + feeds/  # World Bank; parts; control chart; SAM.gov; ADS-B and AIS
    │   ├── image_gen.rs / image_read.rs  # Draw, and a model that sees
    │   └── tests_workflow.rs   # RAII integration tests across the tool suite
    ├── swarm.rs                # Public swarm surface
    ├── swarm/
    │   ├── types.rs            # OrchestratorMode, SwarmRole, SwarmConfig, depth limits
    │   ├── specialists.rs      # The one list: an entry a specialist (names, pack, prompt, method)
    │   ├── config.rs           # Global live SwarmConfig snapshot/update
    │   ├── role_launch.rs      # Strict delegate + Convoy role parsers (rig_lead, epic_lead, …)
    │   ├── prompts.rs          # Orchestrator/role system prompts and allowlists
    │   ├── formulas.rs         # Built-in Convoy templates
    │   ├── convoy/             # DAG validation, wave claim, task state, escalation registry
    │   ├── orchestrate*.rs     # swarm_orchestrate args/schema/dispatch/render/create
    │   ├── persistence/        # Atomic convoys.json snapshots, repo lock, crash recovery
    │   ├── runtime/            # Per-Convoy supervisor (scheduler.rs, control.rs), wave dispatch, completion, refinery retries
    │   ├── refinery/           # Merge queue, journal, bisection, host fast-forward, recovery
    │   ├── refinery_guards/    # Clean host, acceptance filters, backup refs, preservation
    │   ├── worktree/           # Provisioning, commit, registry, guarded prune, scope checks
    │   ├── escalate.rs         # Worker blocker tool and turn-stop signal
    │   └── witness.rs          # Stall/loop detection
    └── tui.rs / tui/           # Inline viewport, boot animation, chrome, composer, render, state; game.rs (a game's tables, asks and closing lines)
```

Operator-facing artifacts: `README.md`, `docs/SWARM_RUNBOOK.md`, `.env.toml.example`, `.gitignore`.

---

## 2. Extension and check/test workflow

1. **Scope first.** Write an atomic task with `touch_paths` that no other active worker touches.
   Add a `depends_on` edge instead of sharing a file. If a contract conflict appears, call
   `escalate_blocker(summary, details, options?)`; do not guess.
2. **Orient with anchored reads.** Use `read_directory`, `file_outline`, `find_symbol`,
   `grep`, and `read_file` (`ranges`/`symbol`). Edits use `patch_lines` with `LINE#HASH`
   anchors; `append_file`/`write_file` only for new or fully owned files.
3. **Add or extend a tool** under `src/loop_v1/tools/`, a file or a directory a tool: implement `rig::tool::Tool`,
   keep the JSON schema minimal, resolve every path via
   `tools::workspace::resolve_workspace_path`, and never read/write real credential files
   (`.env`, `.env.toml`, `config.json`, keys) through tools. A tool is one line in
   `src/loop_v1/tools/registry.rs` — the `native_tools!` list that `ROOT_NATIVE_TOOL_NAMES` and
   `NATIVE_TOOL_COUNT` (currently **76**) are derived from, with the schema byte table, the root
   server's mount chain and the per-name mount in `tool_pack` all expanding the same list — plus
   a line in `tools/permissions/classes.rs` for its class, and the model ceilings in
   `tools/profiles.rs` if a profile should keep it. Then add its name to a pack in
   `tools/tool_pack.rs` if a role should have it.
4. **Add focused tests** in a local `#[cfg(test)] mod tests` (or `tests_workflow.rs` for
   cross-tool behavior). Prefer temp directories with RAII cleanup over mutating the host.
   Offline unit tests must not require a live API key.
5. **Verify in this order** (leave workspace-wide `cargo fmt` and commits to the integrating
   agent, not to parallel subagents):

   ```bash
   cargo check --all-targets
   cargo test
   cargo test <module_or_test_filter> -- --nocapture   # focused debugging only
   ```

   The harness's dirty-edit gate clears only after `cargo_verify` (fmt + check + test).
   `ast_query(mode:"validate")`, `checkpoint_workspace`, `workspace_diff(target:"<checkpoint>")`
   and `/undo` are available for staged refactors; prefer them over wholesale rewrites.
6. **Update docs in the same task** when behavior or counts change: README architecture/tool
   count, this handoff's module map/invariants, and the runbook for operator-visible commands.
   Example configs stay placeholder-only; real `.env.toml` stays gitignored.

---

## 3. Atomic subagent ownership

- **One writer per file per wave.** Mutating work belongs to `polecat`/`engineer` workers in
  isolated `.loop-worktrees` on `loop/task-*` branches. `research` workers are read-only;
  `convoy_lead`/`rig_lead` are read-only orchestrators with `delegate_task` and
  `swarm_orchestrate`.
- **Disjoint scopes are enforced twice:** `claim_ready_wave` serializes tasks whose
  `touch_paths` overlap, and worker completion escalates any commit that changed files outside
  the task's `touch_paths`.
- **`ready_for_refinery` is claimable:** it counts as a successful dependency for `claim_ready_wave`,
  so downstream tasks can be dispatched before the parent lands, while the awaiting task's
  `touch_paths` stay reserved until the Refinery finishes.
- **No hidden handoffs.** The next writer owns a file only after the previous task reached a
  terminal state. Stale `LINE#HASH` anchors and `(attempt, subagent_id)` fencing reject late
  callbacks from superseded workers; nothing is silently merged.
- **Escalate instead of guessing.** Contract contradictions, launch failures, out-of-scope
  edits, dirty worktrees and exhausted Refinery retries become escalation records. Their
  branches/worktrees are preserved for inspection.
- **Cancellation is non-terminal.** `/tasks cancel <id>` (or `delegate_task(action:"cancel")`)
  leaves the task `pending` with an inspection note; it never triggers commit, Refinery,
  escalation or next-wave dispatch.
- **Delegate roles:** `delegate_task` accepts canonical `research`, `polecat`, `convoy_lead`,
  `rig_lead` plus the forty specialists, `analyst` through `blue_team`, and their
  aliases ([docs/SKILLS.md](SKILLS.md) has all of them). `role_launch::parse` rejects unknown
  non-empty names instead of downgrading to `research`
  (blank/absent → research). A specialist is a read-only leaf on the lead model that starts with
  its own method; a task's `skills` list does the same for any role ([docs/SKILLS.md](SKILLS.md)).
  A specialist is registered once, in the one list `src/loop_v1/swarm/specialists.rs` — an entry
  names its variant, its names and aliases, its pack kind, its prompt and its method, and every
  table that names a specialist is generated from it.
- **Convoy task roles are strictly validated at creation:** `tasks[].role` is optional and the
  `swarm_orchestrate` schema lists every canonical name and alias, specialists included.
  `role_launch::parse_convoy` defaults omitted/blank to `polecat`, canonicalizes all
  listed names, and rejects unknown non-empty values before any Convoy state is persisted.

---

## 4. Live smoke test (gated on a real API key)

**Gate:** if there is no locally configured real API key, stop after the offline checks in
section 2. Never paste a key into chat, docs, `.env.toml.example`, tool arguments, checkpoint
notes or test fixtures. Never print the contents of the real config.

Preconditions:

- A key is configured: `OPENAI_API_KEY` or `ANTHROPIC_API_KEY` in the environment, or a
  real, gitignored `.env.toml` with valid `personal` and `or_url` (copy `.env.toml.example`
  and fill it locally). Confirm presence without disclosing values:

  ```bash
  test -f .env.toml && echo "real config present (contents not shown)"
  git status --porcelain=v1    # clean host
  cargo check --all-targets && cargo test
  ```

- No other harness holds `<git-common-dir>/loop/convoys.lock`; host builds cleanly.

Smoke sequence:

1. Launch with `cargo r --release` (or `just run`). Confirm the boot banner reports
   `.env.toml verified` and shows the expected native tool count (76).
2. In the TUI, run `/tools` (native + MCP list), `/model cheap`, `/c`, `/skills`, `/memory`.
3. Send a **read-only** prompt, e.g. “Use `read_directory` and `read_file` to report the
   `package.name` in `Cargo.toml`; do not edit anything.” Verify a tool call, a cited answer
   and no workspace changes.
4. Optional swarm smoke (still read-only tasks):
   ```text
   /swarm mode mayor
   /swarm status
   /convoy new {"title":"smoke","goal":"read-only smoke","dispatch":false,"tasks":[{"id":"scout","prompt":"Report the package name in Cargo.toml with LINE#HASH citations.","role":"research"}]}
   /convoy dispatch convoy-1
   /convoy show convoy-1
   /escalations
   /worktrees
   ```
   A `research` task produces no branch, so `/refinery convoy-1` is a safe no-op if needed
   to exercise the journal/lock path. Do not create code-mutating tasks during the smoke test.
5. Quit with `/q` and re-check `git status --porcelain=v1` and `git worktree list --porcelain`.
   Any preserved branch/worktree follows the runbook; do **not** force-delete it.

Stop the smoke test on auth errors, persistent `429`s or provider outages; use `Alt+R`/`:retry`
for a single immediate backoff retry and `/model` to switch presets. Offline tests remain the
source of truth for CI.

---

## 5. Invariants (must hold after any change)

1. **Secret safety:** only real config files are discovered; `*.example`, `*.sample`,
   `*.template`, `*.dist`, `*.schema` and symlinks resolving to them are never loaded. Real
   credential paths remain blocked by the workspace sandbox and gitignored.
2. **Path sandbox:** every filesystem tool resolves through the canonical workspace root,
   including symlinks and not-yet-created targets.
3. **Anchored edits:** reads carry `LINE#HASH`; mutations verify anchors; `.rs`/`Cargo.toml`
   edits mark the workspace unverified until `cargo_verify` passes.
4. **Durable-first Convoy state:** snapshot writes are atomic and write-ahead; a failed write
   leaves memory unchanged and poisons health; mutating/JSON actions require durability; a
   repo lock excludes a second harness; per-Convoy supervisor progression is event-driven and
   serialized via process-local advancement locks (pause stops new automatic claims and auto-refinery
   starts while allowing in-flight work to finish; manual Refinery remains available); restarts
   requeue `running` tasks with no automatic startup scan or auto-dispatch; manual dispatch or
   explicit resume drives ready work; journal recovery runs only on an explicit refinery action.
5. **Generation safety:** every completion/escalation/Refinery update is fenced by
   `(attempt, subagent_id)`; stale callbacks are ignored without side effects. The retry cap bounds
   automatic re-dispatch **after a rejection**, not the initial batch: `max_refinery_retries = 0`
   still performs one normal Refinery attempt and then escalates with zero re-dispatches (default 2
   allows two fix-up dispatches). `resolve_escalation --requeue` is never a generic `running` retry:
   it needs an unresolved record on a still-`escalated` task at the recorded attempt (legacy
   attempt 0 needs only `escalated`); a mismatch refuses the resolve without partial mutation.
6. **Host preservation:** the Refinery never stashes, resets or checks out host state; it runs
   integration and acceptance filters in `.loop-worktrees/_refinery` and fast-forwards only a
   clean, unmoved host. Journal phases precede mutation; stale unlanded tips are backed up to
   `refs/loop/refinery-backups/` before any reset. Replay requires the same candidate identity (or
   an empty queue), so a different batch verifies fresh: an old landed tip already contained in
   host HEAD is archived and advanced rather than permanently blocking later Convoys. Never delete
   branches/worktrees to bypass these guards.
7. **Role discipline:** tool servers are role-scoped; leaf workers do not delegate;
   `config`/`prune` are Mayor-only; depth and retry settings are clamped.
8. **Fail closed and loud:** validation, persistence, journal, lock and scope failures preserve
   state and surface actionable errors rather than repairing by destruction.

---

## 6. Remaining limitations and backlog

- The harness includes a thin, short-lived headless CLI facade (`refinery swarm '<json>'` /
  `refinery swarm -`) for offline-safe inspection (`list`, `show`, `health`, `escalations`,
  `worktrees`, `config`/`scheduler` status, `formulas`, `create`/`formula` with `dispatch: false`).
  Live execution (`dispatch`, `refinery`, supervisor `pause`/`resume`) requires the interactive TUI
  or a long-lived harness host; there is no background daemon or HTTP remote control plane yet.
- Supervisor state (`running` vs `paused`) is process-local in memory per Convoy. There is no durable
  pause state in `convoys.json`, no automatic startup scan, and no daemon; after a restart, tasks are
  requeued to `pending` and must be explicitly dispatched or resumed.
- Convoy state is a single per-repo JSON snapshot guarded by a process lock. There is no
  distributed/database-backed scheduler, cross-repo orchestration or CRDT-style merging.
- Crash recovery covers Convoy snapshots, `running` tasks and the Refinery journal. In-flight
  LLM streams are recovered per tool step, but a hard process kill still requires operator
  review after restart; no automatic re-dispatch is performed.
- Journal replay is intentionally narrow (same full candidate identity or an empty queue); a
  different Convoy is a fresh batch after the safe archive of an already-landed tip. Legacy
  unjournalled tips still require a deliberate operator landing before a later run.
- `acceptance_filter` is only a `cargo test` name filter executed by the built-in verifier.
  Arbitrary shell checks, custom verifier commands and per-task shell hooks are not exposed.
- A full-suite pass is mandatory; if an acceptance filter fails, the entire candidate batch is
  rejected (only full-suite failures are bisected). Partial landing is intentionally absent.
- Escalated/failed/cancelled branches and worktrees are preserved by design; cleanup is a
  deliberate operator action via guarded `/worktrees prune`, never an automatic reset.
- `prune --force` exists for explicit emergency use but must not be used to bypass dirty or
  unmerged guards; escalate and inspect instead.
- Tool allowlists for Mayor/lead roles are code-defined (with `mayor_mcp_allowlist`
  configurable and intersected with `root_mcp_exposure`); root MCP schemas can be narrowed
  via `root_mcp_exposure` (default empty = expose all); MCP child process startup is eager by default and deferred by `[mcp] lazy = true`.
- Concurrent interactive tabs are implemented in the Workbench (`/tab new`, `/tab switch <id>`,
  `/tabnext`/`/tabprev`, `/tabclose`, `/tabs`), with per-tab history, turns, drafts and budgets;
  `/context` (`/tokens`) provides honest fast local token estimation across assembled system prompt,
  tool schemas (native and active MCP breakdown), history distribution, compaction counts, and largest contributors.
  The general per-turn Context Compiler, SQL-backed state, web documentation scraping and an
  alternative UI remain ideas in `prompt.txt`; none are implemented here.
- Live provider behavior (auth, rate limits, SSE stalls) cannot be covered by offline unit
  tests; the gated smoke test in section 4 is the only end-to-end check.
