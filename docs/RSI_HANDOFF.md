# RSI Handoff: extending `refinery` safely

This document is the handoff for the next recursive-self-improvement (RSI) agent. It maps the
code, defines the extension/verification loop, and states the invariants that must survive
future changes. Pair it with [SWARM_RUNBOOK.md](SWARM_RUNBOOK.md) for operator procedures.

---

## 1. Entry points and module map

```text
refinery is four crates, and the arrows point down only: the application depends on the three
crates, the tools crate depends on the memory crate, the memory and the tools crates depend on
the base.

crates/base/                  # refinery-base: paths, keys, configuration, build provenance, retries, the model presets, the roles, the class of a tool
├── build.rs                  # The base crate's build script: the build's Git identity and source fingerprint
└── src/
    ├── lib.rs                # Crate root (`Result`, `AnyError`, `install_tls_provider`)
    ├── dotenv.rs / dotenv/   # Typed config (`config.rs`) and the key lookup order (`load/`); template rejection
    ├── llm_retry.rs + llm_retry/ # Error classification, backoff, post-429 pacing
    ├── model_spec.rs         # The model presets and what a config's `model` reads
    ├── tool_class.rs         # What each tool does to a workspace: its class and its verb
    ├── roles.rs + roles/     # The role table: `specialists.rs` (the one list), `role_launch.rs`, `types.rs`
    ├── build_info.rs + build_info/fingerprint.rs # Build provenance, and the source fingerprint
    ├── workspace.rs          # `WORKSPACE_ROOT`, the root a tool resolves its paths against
    └── paths.rs / keys.rs / dates.rs / usage.rs / budget.rs + budget/ / mcp.rs + mcp/ / compaction.rs / verbosity.rs / session.rs / autonomy.rs / local.rs / json.rs / base64.rs / zip.rs / cache_dir.rs / shipped.rs

crates/memory/                # refinery-memory: the notes, the ledger, the sources, and the migrations
├── migrations/               # The seven SQL files that make the tables
└── src/
    ├── lib.rs                # The store, and `MIGRATOR`, the one migrator
    └── notes.rs / ledger.rs / sources.rs / cite.rs / watches.rs / ach.rs / dossier.rs + dossier/ / decisions.rs + decisions/ / games.rs / tools.rs / source_tools.rs

crates/tools/                 # refinery-tools: the tools, the approval broker, the permission hook
└── src/
    ├── workspace.rs + workspace/ # Canonical path sandbox, LINE#HASH (`anchors.rs`), secret guard, task scopes and policy, verify flag
    ├── session.rs            # The stable workspace of a session, propagated across async boundaries
    ├── approval.rs           # What the user has been asked, and their answer
    ├── permissions.rs + permissions/ # What the user has answered this run (`rules.rs`); the one line about a call (`summary.rs`)
    ├── fs_read.rs + fs_read/ / fs_write.rs + fs_write/ / grep.rs + grep/ / diff.rs + diff/ / outline.rs + outline/ / find_symbol.rs / inspect_crate.rs + inspect_crate/
    ├── refactor.rs / checkpoint.rs + checkpoint/ / ast_query.rs + ast_query/ / code_context.rs + code_context/
    ├── cargo.rs + cargo/     # cargo_check/clippy/test/fmt/verify with anchored diagnostics
    ├── host_audit.rs + host_audit/  # `host_audit`: this machine read layer by layer, read-only
    ├── web.rs + web/ / search.rs + search/ / wayback.rs / rss.rs / kept.rs / watch.rs + watch/ / library.rs + library/ # `web_fetch` kept as a source, `docs_search`, `web_search`, the Wayback Machine, `feed_read`, the cache, the watches, the library
    ├── ach.rs + ach/         # The competing-hypotheses tool
    ├── osint.rs + osint/ / osint_lookup.rs + osint_lookup/ / ioc.rs + ioc/ / mail.rs / sanctions.rs + sanctions/  # The OSINT reads
    ├── public_record.rs + public_record/ / attack.rs + attack/ / advisory.rs + advisory/  # contract, congress, govinfo, crs, edgar, case; ATT&CK; NVD and CISA KEV
    ├── country.rs + country/ / datasheet.rs / spc.rs + spc/ / sam.rs + sam/ / feeds.rs + feeds/  # World Bank; parts; control chart; SAM.gov; ADS-B and AIS
    ├── shell.rs / http.rs / xml.rs / pdf.rs / data.rs / data_env.rs / process_tree.rs
    └── tests_workflow.rs     # RAII integration tests across the tool suite

src/                          # the application (`refinery`)
├── main.rs                   # Binary entry (`ExitCode` error reporting)
├── lib.rs                    # Crate root (`Result<T>`, `AnyError`); module declarations, re-exports, and the `memory` and `tools` aliases
├── system.md                 # Embedded self-improvement system prompt
├── mayor_system.md           # Mayor-mode orchestrator contract
├── agent.rs + agent/         # Tokio select! loop, concurrent tab turns, prompt queue, TUI frames, bounded shutdown; commands/, turn/, prune/, session.rs, verification.rs
├── catalog.rs + catalog/     # The one list of the native tools: `root_set.rs`, `profiles.rs`, `tool_pack.rs` + `tool_pack/`, the running `ToolRegistry` in `tool_registry.rs`
├── budget.rs + budget/       # Turn/token/USD budget hook, limits, notices (the configuration is the base's)
├── mcp.rs + mcp/             # stdio MCP child-process hub and the shared tool catalog
├── model.rs                  # Model client construction and token/cost accounting
├── local.rs                  # The model on this machine
├── image/                    # `image_gen` (`generate.rs`) and `image_read` (`read.rs` + `read/`), the local and cloud engines, the pinned fetches
├── cli.rs                    # The command line: the states the UI opens in, their flags, completions
├── headless.rs + headless/   # Short-lived CLI facade (`refinery swarm --headless`) and split test suite
├── skills.rs + skills/       # Skills: built-in, user, workspace; the index in the prompt and the `skill` tool
├── prompt_invariant.rs       # The guard: a shipped prompt may only name tools its reader can call
├── memory_cli.rs             # `refinery memory`: the notes, the ledger, the sources, from a shell
├── decide.rs + decide/       # `/decide`: the draft, challenge and score leaves, the report, the slug; the `decide` tool is `decide/tool.rs`
├── redteam.rs + redteam/     # `/redteam`: four stance leaves, a synthesis, the report and its card
├── proofpatch.rs + proofpatch/  # ProofPatch contracts, CLI, evidence, contract benches
├── loop_lab.rs + loop_lab/   # Loop Lab schema, fixtures, runner, comparator
├── wargame.rs + wargame/     # The matrix game: scenario.rs, briefing.rs, engine/ (machine, ruling, side, white_cell, after_action), tabs.rs, tools.rs, log.rs, cli.rs
├── swarm.rs + swarm/         # Public swarm surface: convoy/, delegate.rs + delegate/ (`delegate_task`), host_patch.rs (the root-only verified host commit), orchestrate*.rs + orchestrate/, persistence/, prompts.rs, refinery/, refinery_guards/, runtime/, task_packet.rs, tool_exposure.rs, escalate.rs, formulas.rs, witness.rs, worker_result.rs, worktree/, contract.rs, config.rs
└── tui.rs + tui/             # Inline viewport, boot animation, chrome, composer, render, state; game.rs (a game's tables, asks and closing lines)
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
3. **Add or extend a tool** under `crates/tools/src/`, a file or a directory a tool: implement `rig::tool::Tool`,
   keep the JSON schema minimal, resolve every path via
   `tools::workspace::resolve_workspace_path`, and never read/write real credential files
   (`.env`, `.env.toml`, `config.json`, keys) through tools. A tool is one entry in
   `src/catalog.rs` — the `native_tools!` list that `ROOT_NATIVE_TOOL_NAMES` and
   `NATIVE_TOOL_COUNT` (currently **76**) are derived from, with the schema byte table, the root
   server's mount chain and the per-name mount in `tool_pack` all expanding the same list — plus
   a line for its class in the base crate's `tool_class.rs`, and the model ceilings in
   `src/catalog/profiles.rs` if a profile should keep it. Then add its name to a pack in
   `src/catalog/tool_pack.rs` if a role should have it.
4. **Add focused tests** in a local `#[cfg(test)] mod tests` (or `tests_workflow.rs` for
   cross-tool behavior). Prefer temp directories with RAII cleanup over mutating the host.
   Offline unit tests must not require a live API key.
5. **Verify in this order** (leave workspace-wide `cargo fmt` and commits to the integrating
   agent, not to parallel subagents):

   ```bash
   cargo check --workspace --all-targets --locked
   cargo test --workspace --locked
   cargo test -p <crate> <module_or_test_filter> -- --nocapture   # focused debugging only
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
  A specialist is registered once, in the one list `crates/base/src/roles/specialists.rs` — an entry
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
  cargo check --workspace --all-targets --locked && cargo test --workspace --locked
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

- The harness includes a thin, short-lived headless CLI facade (`refinery swarm --headless '<json>'` /
  `refinery swarm --headless -`) for offline-safe inspection (`list`, `show`, `health`, `escalations`,
  `worktrees`, `config`/`scheduler` status, `formulas`, `create`/`formula` with `dispatch: false`).
  Live execution through the facade (`dispatch`, `refinery`, supervisor `pause`/`resume`) still
  requires the interactive TUI — the next bullet is the one scripted exception — and there is no
  background daemon or HTTP remote control plane yet.
- `refinery swarm --run <CONVOY_ID>` is the scripted path to live execution: one process that starts
  the scheduler, waits until the Convoy can no longer move, and prints one JSON report. It needs an
  unattended shell policy (`[swarm.run.shell]` or `--allow-shell`); with none, a worker's `shell` call
  is refused. Under the default `[mcp] lazy = true` it boots no MCP server, so its workers reach
  native tools only; `lazy = false` connects the configured servers at boot. It cannot answer an
  escalation or approve a `manual_landing` branch — those still need the UI.
- Supervisor pause state is durable: the flag lives in `convoys.json`, so a paused Convoy is still
  paused after a restart, and a restart does not refund `refinery_retries`. There is still no
  automatic startup scan and no daemon; after a restart, `running` tasks are requeued to `pending`
  and must be explicitly dispatched or resumed.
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
  via `root_mcp_exposure` (default empty = expose all); MCP child process startup and schema discovery are deferred by default (`[mcp] lazy = true`) and eager under `lazy = false`.
- Concurrent interactive tabs are implemented in the Workbench (`/tab new`, `/tab switch <id>`,
  `/tabnext`/`/tabprev`, `/tabclose`, `/tabs`), with per-tab history, turns, drafts and budgets;
  `/context` (`/tokens`) provides honest fast local token estimation across assembled system prompt,
  tool schemas (native and active MCP breakdown), history distribution, compaction counts, and largest contributors.
  The general per-turn Context Compiler, SQL-backed state, web documentation scraping and an
  alternative UI remain ideas in `prompt.txt`; none are implemented here.
- Live provider behavior (auth, rate limits, SSE stalls) cannot be covered by offline unit
  tests; the gated smoke test in section 4 is the only end-to-end check.
