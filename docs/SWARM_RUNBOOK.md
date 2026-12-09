# Swarm Operator Runbook

This runbook describes the interactive `refinery` harness and its headless JSON
control CLI (`refinery swarm --headless '<json>'` / `refinery swarm --headless -`). There is no separate swarm
daemon: operations run through TUI slash commands, the native `swarm_orchestrate` tool, or the thin
headless CLI facade. The harness mounts **76 native tools** plus connected MCP tools.

Key locations (all paths are under the repository's **git common dir**, which is `.git`
for a normal checkout and the shared dir for linked worktrees):

| Artifact | Path | Purpose |
| :--- | :--- | :--- |
| Convoy state | `<git-common-dir>/loop/convoys.json` | Atomic v1 snapshot of Convoys, tasks, escalations, counters/history |
| Convoy lock | `<git-common-dir>/loop/convoys.lock` | Advisory repo lock; one harness per repository |
| Refinery journal | `<git-common-dir>/loop/refinery.json` | Batch phase, verified SHA, candidates, diagnostics, outcome |
| Refinery lock | `<git-common-dir>/loop/refinery.lock` | Serializes Refinery batches across processes |
| Backup refs | `refs/loop/refinery-backups/<phase>-<ts>-<pid>-<n>` | Durable preservation of stale/unlanded Refinery tips |
| Task worktrees | `<git-root>/.loop-worktrees/task-<slug>-<instance>` | Isolated Polecat branches `loop/task-<slug>-<instance>` |
| Refinery worktree | `<git-root>/.loop-worktrees/_refinery` | Dedicated `loop/refinery` branch used for merges/verification |

> **Never** delete branches or worktrees to bypass a guard. Do not run `git branch -D loop/...`,
> `git worktree remove --force`, `rm -rf .loop-worktrees`, `git reset --hard`, or edit/delete
> the snapshot/journal/lock files to "fix" a refusal. Every refusal preserves state for
> inspection; follow the recovery steps below instead.

---

## 1. Clean-host prerequisite (do this before every dispatch/refine)

The Refinery refuses to start when the host tree is dirty and refuses to fast-forward if the
host moved or became dirty while verification was running. It never stashes, resets, or
checks out host state for you. Start from a clean, building host:

```bash
ROOT=$(git rev-parse --show-toplevel)
COMMON=$(cd "$ROOT" && git rev-parse --git-common-dir)

git -C "$ROOT" status --porcelain=v1          # MUST be empty
git -C "$ROOT" diff --quiet && git -C "$ROOT" diff --cached --quiet && echo "host clean"
cargo check --workspace --all-targets --locked && cargo test --workspace --locked        # host must build/pass before workers branch from it
ls -la "$COMMON/loop"                          # snapshot/journal/lock visibility (read-only)
test -f .env.toml && echo "real config present" # never cat/print the file or its keys
```

- Copy `.env.toml.example` → `.env.toml` and fill in real credentials locally. `.env.toml`
  is gitignored; `*.example` templates are **never** loaded by the config discovery code.
- Only one harness may own the repo. If another process holds `convoys.lock`, stop it with
  `/q` (graceful shutdown) and wait. The OS releases the advisory lock on process exit;
  do **not** remove the lock file.
- Keep the host clean until the batch lands. If you must edit the host mid-flight, expect the
  Refinery to skip the fast-forward and leave the verified commit on `loop/refinery`.

### Compact integration status and deliberate host landing

Use `swarm_orchestrate(action="status")` for a bounded view of host branch/HEAD, changed and
untracked paths, actionable Convoys, and candidate worktrees. `present_but_uncommitted` is not
`landed`. Read actions are compact by default; pass `summary_only=false` to inspect full Convoy
prompts/evidence or the flat worktree inventory. Compact classification fails closed: unknown
ancestry remains actionable rather than being reported as merged.

Status JSON also contains a `build` provenance object, and human output includes a concise `Build:` line. It compares the binary's build-time Git HEAD and deterministic source fingerprint with the current host HEAD and a fingerprint recomputed on every status request. `source_drift` means `restart_required=true`; source-identical `head_drift` means restart is not required; `match` means both agree. When missing Git data or an unreadable/symlinked source input prevents a required comparison, the state is `unverified` with unknown fields rather than a false all-clear. The native capability count is reported separately.

The std-only FNV-1a input set is the `src` of every workspace member with its embedded assets of any extension, package/workspace Cargo manifests and lockfiles, and the base crate's build script (`crates/base/build.rs`). Documentation directories, README files, `src/prompt.md`, operator `prompt.txt`, credentials/secrets, `target`, `.git`, `.loop-worktrees`, timestamps, and absolute paths are excluded. Unknown source extensions are included conservatively so `include_str!`/`include_bytes!` assets cannot silently evade drift detection. Build reruns watch source/manifests only—not Git HEAD—so a HEAD-only move does not rebuild. FNV-1a is deterministic drift detection, not a cryptographic integrity boundary. Use interactive `/status` for the revision/fingerprint detail; `/swarm status` retains its existing SwarmConfig meaning.
Full, unfiltered `cargo_verify` binds its success to the post-format source fingerprint and reports `source_rev`. The status `verification` object compares that revision with current source: `current`, `stale` (including direct external edits), `pending`, `unrecorded`, or `unknown`. Filtered runs and failed checks never acquire a verified-current claim. Complete checkpoints similarly record source identity from captured bytes; partial/capped/scoped or legacy checkpoints report unknown provenance, and restore invalidates verification rather than marking restored bytes tested.

`read_file` headers include full-content `rev` identities. Pass one as `patch_lines(expected_rev=...)` to reject stale input before writing; patch results report old→new revisions and preserve rollback identity. These hashes provide optimistic concurrency, not cryptographic integrity.

When the user explicitly asks to commit a direct-host patch, standard-mode root can call
`commit_host_patch(message, note?)`. It runs the complete unfiltered verification suite, saves and
checks a full checkpoint, then uses fixed Git operations to commit only the active workspace. It
refuses secrets, detached HEADs, concurrent host writers, scoped/delegated workers, moving HEADs,
and unsafe staging overlap. The verified source fingerprint is checked again after staging and immediately before commit, so source drift also refuses landing. It never stashes, resets, or accepts arbitrary Git arguments. The tool
is deliberately unavailable to Mayor-mode and subagents; isolated worker branches still land
through Refinery.


Choose startup policy (all are live `config` actions; `config` and `prune` are Mayor-only from
child tasks):

```text
/swarm status                       # print current SwarmConfig
/swarm mode mayor                   # or: /swarm standard
/swarm depth 4                      # 1..=8, hard ceiling 8
/swarm witness on                   # stall/loop detection
/swarm auto-worktree on             # isolate polecats in .loop-worktrees
/swarm auto-refinery on             # land verified worker branches automatically
```

Equivalent tool call:

```json
{"action":"config","mode":"mayor","max_depth":4,"auto_worktree":true,"auto_refinery":true,"witness_enabled":true}
```

Startup with `AgentLoop::from_env` (the normal `cargo r --release` / `just run` path) initializes
durable Convoy state **before** any worker can launch. If a snapshot is corrupt or the repo is
locked, startup fails with `convoy persistence initialization failed: ...`; fix that before
proceeding.

---

## 2. Command surface (exact syntax)

| TUI command | Native tool payload | Notes |
| :--- | :--- | :--- |
| `/swarm status`, `/swarm mode mayor\|standard`, `/swarm depth N`, `/swarm witness on\|off`, `/swarm auto-worktree on\|off`, `/swarm auto-refinery on\|off` | `{"action":"config", ...}` | Runtime config; not persisted to `.env.toml` |
| `/status` | `{"action":"status"}` | Build/current Git revisions, source fingerprints, drift state, and restart requirement |
| `/swarm scheduler [ID]` | `{"action":"scheduler","scheduler_action":"status"[,"convoy_id":"..."]}` | Query supervisor status (`running` \| `paused`) across all Convoys or for a single Convoy |
| `/swarm pause <id>` | `{"action":"scheduler","scheduler_action":"pause","convoy_id":"..."}` | Pause supervisor for a Convoy; stops new automatic claims & auto-refinery; in-flight work finishes |
| `/swarm resume <id>` (alias: `/swarm start <id>`) | `{"action":"scheduler","scheduler_action":"resume"|"start","convoy_id":"..."}` | Resume supervisor; runs ready Refinery candidates and dispatches ready waves |
| `/convoy new <json object>` | `{"action":"create", ...}` | JSON object may contain `title`, `goal`, `tasks`, `dispatch`, `json_output`, `acceptance_filter` |
| `/convoy formula <name> [title] [goal]` or `/convoy formula <json object>` | `{"action":"formula", ...}` | Expands a built-in formula; `/swarm` has no formula shortcut |
| `swarm_orchestrate(action:"formulas")` | `{"action":"formulas"}` | List built-in formulas |
| `/convoy list` | `{"action":"list"}` | One line per Convoy with `task:status` pairs |
| `/convoy show <id>` | `{"action":"show","convoy_id":"..."}` | Full DAG, attempts, branches, history |
| `/convoy dispatch <id>` | `{"action":"dispatch","convoy_id":"..."}` | Claims one ready, path-disjoint wave |
| `/refinery <id> [--no-prune]` | `{"action":"refinery","convoy_id":"...","prune":true|false}` | "Refine" the Convoy: verify + accept + land |
| `/escalations`, `/escalations all` | `{"action":"escalations","unresolved_only":true|false}` | Blocker registry |
| `/escalations resolve <id> [--requeue] <resolution text>` | `{"action":"resolve_escalation","escalation_id":N,"requeue":bool,"resolution":"..."}` | Resolve; `--requeue` only for an unresolved record on a still-`escalated` task at the recorded attempt (no generic `running` retry) |
| `swarm_orchestrate(action:"health", json_output:true)` | `{"action":"health","json_output":true}` | Persistence health: durable?, path, writes, failures, last error |
| `/worktrees` | `{"action":"worktrees"}` | Branch, HEAD, path, `[dirty]`, `[refinery]` flags |
| `/worktrees prune` | `{"action":"prune","force":false}` | Remove only clean, already-merged worktrees (Mayor-only) |
| `/tasks`, `/tasks cancel <id\|all>` | `delegate_task(action:"list"\|"cancel", task_id:N)` | Worker monitoring/cancellation |

Notes:

- **`tasks_json`:** the current schema has no string field named `tasks_json`. Pass
  `tasks` as a JSON **array** of task specs; `/convoy new` takes the same object and injects
  `action: "create"` for you.
- There is no separate `refine` action; "refine/refining a Convoy" means the `refinery`
  action (`/refinery <id>`), which is deferred to a background TUI job and reports its result
  in scrollback.
- `json_output: true` requires durable state; in memory-only mode mutating and JSON actions are
  rejected before they change anything.
- **Tabs and context:** the host Workbench runs independent tabs concurrently (`/tab new [title]`,
  `/tab switch <id>`, `/tabnext`/`/tabprev`, `/tabs`, `/tabclose [id]`). Swarm commands act on the
  active tab; `/context` (`/tokens`) reports that tab's token/compaction budget, and cancelling a
  running turn uses the scope of the tab that started it.

### Supervised Autonomous Operation (`/swarm scheduler`, `pause`, `resume`)

Automatic wave dispatch and Refinery progression are event-driven—triggered by worker completion and Refinery completion events—and serialized per Convoy through an in-memory advancement lock (`src/swarm/runtime/scheduler.rs`).

- **Interface:**
  - TUI commands: `/swarm scheduler [ID]`, `/swarm pause <id>`, `/swarm resume <id>` (alias: `/swarm start <id>`).
  - Native tool payload: `{"action":"scheduler", "scheduler_action":"status"|"pause"|"resume"|"start" [, "convoy_id":"..."]}`.
  - `scheduler_action` defaults to `"status"`. `convoy_id` is optional for status queries and required for control actions (`pause`, `resume`, `start`).
- **Pause behavior:**
  - Pausing a Convoy marks its supervisor `paused`.
  - Ongoing, in-flight Polecat workers are not interrupted; they continue executing and may commit their task worktree upon normal completion.
  - An already-admitted Refinery pass is permitted to finish.
  - New automatic claims (`dispatch_ready_wave_automatic`) and new automatic Refinery starts (`begin_automatic_refinery`) are immediately blocked for that Convoy.
  - **Manual Refinery remains available:** operators may always invoke `/refinery <id>` (or `action: "refinery"`) directly even when a Convoy is paused.
- **Resume behavior:**
  - Resuming a Convoy clears its durable pause flag, acquires the per-Convoy advancement lock, checks for pending Refinery candidates (when `auto_refinery` is enabled), and dispatches ready waves.
  - Manual dispatch (`/convoy dispatch <id>` or `action: "dispatch"`) is ungated: it claims one ready wave even while the Convoy is paused. It deliberately does **not** clear the durable pause flag, so a one-off manual wave cannot silently restart the automatic loop — an operator who paused still has to `/swarm resume <id>` explicitly.
- **Durable pause state:**
  - Whether a Convoy is paused is written to `<git-common-dir>/loop/convoys.json` as `paused_convoys`, so a pause survives a restart. The advancement locks stay process-local and in memory; only the pause flag is durable.
  - The list holds at most 512 ids, the oldest dropped first. A Convoy absent from it is running.
- **Restart recovery:**
  - On harness restart, any tasks left in `running` state are requeued to `pending` with incremented `attempt` counters, history entries, and cleared worker pointers.
  - A Convoy that was paused is still paused after a restart, and stays paused until `/swarm resume <id>`.
  - A restart does **not** refund `refinery_retries`. A task that had spent its budget has still spent it, so a crash is not a free retry.
  - There is **no automatic startup scan**, no daemon, and no automatic wave dispatch or Refinery run on startup.
  - Operators must review state with `/convoy show <id>` and explicitly dispatch or resume ready work via `/convoy dispatch <id>` or `/swarm resume <id>`.
### Headless JSON Control Facade (`refinery swarm --headless`)

The CLI accepts swarm action JSON either as an argument or from stdin:

```bash
# Direct argument
refinery swarm --headless '{"action": "health"}'
refinery swarm --headless '{"action": "list"}'
refinery swarm --headless '{"action": "status"}' # integration + build/source provenance
refinery swarm --headless '{"action": "show", "convoy_id": "convoy-1"}'

# Stdin payload
cat request.json | refinery swarm --headless -
```

`refinery headless` is the same command under its own name; `refinery swarm` without
`--headless` opens the terminal UI in the swarm state ([docs/CLI.md](CLI.md)).

**Short-lived process limits:**
- **Allowed actions (offline / process-local status):** `list`, `show`, `status`, `health`, `escalations`, `worktrees`, `config`/`scheduler` (status queries), `formulas`, `create` (`dispatch: false`), `formula` (`dispatch: false`).
- **Rejected actions (`requires_live_runtime: true`):** `dispatch`, `refinery`, `resolve`/`resolve_escalation`, live supervisor controls (`pause`, `resume`, `start`), and `create`/`formula` with dispatch enabled. A short-lived CLI process cannot sustain background worker execution across process exit.
- **Offline visibility:** Headless configuration is process-local to that invocation, and scheduler status cannot observe a live TUI session's pause state. Normal repository/store initialization still precedes status.
- **Durability:** Read-only text status may use the memory-only store; scheduler controls and JSON output require durable persistence.
- **Output:** Exactly one machine-readable JSON value on stdout; diagnostics routed to stderr.

**The unattended run (`refinery swarm --run <id>`)** is the one command that drives a Convoy
without the UI. It resumes the Convoy, clearing the durable pause flag, waits for quiescence,
prints one JSON report and exits `0` only on `status: "completed"`. `--timeout <SECONDS>`
(1 to 86400, default 3600, over `[swarm.run] timeout_secs`) and repeatable
`--allow-shell <PATTERN>` both require `--run`. A run answers nobody: it cannot resolve an
escalation or approve a `manual_landing` branch, and under the default `[mcp] lazy = true` it
starts no MCP server, so its workers reach native tools only. A shell command is refused before
the approval broker unless a `[[swarm.run.shell]]`
grant or an `--allow-shell` pattern names the whole command, and any command carrying a shell
control operator is refused whatever the grants say. [docs/CLI.md](CLI.md) has every report
field and status.


### Create a Convoy (with or without immediate dispatch)

```json
{
  "action": "create",
  "title": "docs + tests sweep",
  "goal": "Harden the orchestration docs with matching tests",
  "dispatch": false,
  "tasks": [
    {
      "id": "docs",
      "title": "Update runbook",
      "prompt": "Update docs/SWARM_RUNBOOK.md only; verify links and commands.",
      "role": "polecat",
      "touch_paths": ["docs/SWARM_RUNBOOK.md"],
      "acceptance_filter": "swarm::",
      "model": "cheap",
      "max_turns": 40
    },
    {
      "id": "tests",
      "title": "Add coverage",
      "prompt": "Add focused dotenv discovery tests in crates/base/src/dotenv.rs.",
      "role": "polecat",
      "touch_paths": ["crates/base/src/dotenv.rs"],
      "depends_on": ["docs"]
    }
  ]
}
```

`create` validates non-empty unique IDs/prompts, known dependencies and acyclicity. Omitted
`role` defaults to `polecat`; `touch_paths` are normalized and must be disjoint between
simultaneously running mutating tasks (exact match or directory-prefix overlap blocks the
second task until the first leaves `running`/`ready_for_refinery`). `dispatch` defaults to
`true`, so set it to `false` to review the DAG first.

A role that can write the workspace must name non-empty `touch_paths`; a Convoy that omits
them is rejected before it is written, so a worker cannot be handed an unbounded patch. A
`touch_paths` entry that names a protected path is rejected the same way, and a worker inside
a task workspace is refused a write to one. Protected paths are the harness's own guards — the
system prompts, the refinery merge path, the workspace path policy — and a worker that edited
them could disable the checks that bound it.
`tasks[].role` is optional and strictly parsed at `create`: omitted/blank → `polecat`. The
`swarm_orchestrate` schema advertises the canonical names (`research`, `polecat`, `convoy_lead`,
`rig_lead`, and the forty specialists, `analyst` through `blue_team`) and every
supported alias (the workers' and leads' in the next sentence, and each specialist's in
[docs/SKILLS.md](SKILLS.md): `engineer`, `worker`, `impl`, `convoy-lead`, `lead`, `planner`,
`rig-lead`, `epic_lead`, `architect`, and each specialist's besides); matching is
case-insensitive. Any other non-empty value is rejected before a Convoy is written, so a typo cannot
silently become `research`.
Use `/convoy show <convoy-id>` to inspect the normalized role.

### Create + auto_refinery

```text
/swarm auto-refinery on
/convoy new {"title":"quickfix","goal":"...","tasks":[{"id":"fix","prompt":"Fix only src/...","role":"polecat","touch_paths":["src/..."],"acceptance_filter":"dotenv::tests"}]}
```

With `auto_worktree: true` and `auto_refinery: true`, a Polecat is provisioned in an isolated
worktree, its changes are auto-committed on `loop/task-*`, the task becomes
`ready_for_refinery`, and the Refinery is invoked automatically on worker completion. Use
`/convoy show <id>` to read the outcome; if automatic landing was disabled, branches queue
until you run `/refinery <id>`.

### Dispatch / list / show / refine

```text
/convoy list
/convoy show convoy-1
/convoy dispatch convoy-1
/refinery convoy-1            # prune clean merged worktrees afterwards (default)
/refinery convoy-1 --no-prune # keep worktrees for inspection
```

`dispatch` claims only `pending` tasks whose dependencies are `completed`. A dependency that is
merely `ready_for_refinery` does not count: its branch has not been merged, so it is not on the
base the dependent would build from, and claiming the dependent early silently drops the
upstream work. The awaiting task continues to reserve its `touch_paths` until landing.
A Convoy with no claimable wave is a no-op ("No dependency-ready tasks ..."), not a retry of
running work.

---

## 3. Role matrix (canonical names and aliases)

| Canonical role | Accepted aliases | Worktree | Tool sandbox | Orchestration | Default model / turns |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `research` (Scout) | `research` | No | Read-only: `read_directory`/`read_file`/`file_outline`, `code_context`, `grep`, `find_symbol`, `inspect_crate`, `web_fetch`, `docs_search`, `pdf_read`, `escalate_blocker` | None | `worker_model` (`cheap`), 20–40 turns |
| `polecat` | `polecat`, `engineer`, `worker`, `impl` | Yes when `auto_worktree` on | Read tools + `write_file`/`patch_lines`/`move_file`/`delete_file`, `refactor_rename`, `ast_query`, `cargo_verify`, `workspace_diff`, `pdf_write`, `web_fetch`, `docs_search`, `escalate_blocker` | None (leaf; must not delegate) | `worker_model` (`cheap`), 25–60 turns |
| `convoy_lead` | `convoy_lead`, `convoy-lead`, `lead`, `planner` | No | Read tools (`read_directory`/`read_file`/`file_outline`, `code_context`, `grep`, `find_symbol`), `web_fetch`, `docs_search`, `pdf_read`, `delegate_task`, `swarm_orchestrate`, `escalate_blocker` | Yes while `depth < max_depth` | `lead_model` (`glm`), ≥60 turns |
| `rig_lead` | `rig_lead`, `rig-lead`, `epic_lead`, `architect` | No | Same lead sandbox as `convoy_lead` | Yes while `depth < max_depth` | `lead_model` (`glm`), ≥80 turns |
| the forty specialists | each one's in [docs/SKILLS.md](SKILLS.md) | No | see below | None (leaf; must not delegate) | `lead_model` (`glm`), 20–40 turns |

- Convoy task specs use `role_launch::parse_convoy`: omitted/blank → `polecat`, canonical names and
  every alias above are accepted, and unknown non-empty names fail `create` before any state is
  persisted. The `swarm_orchestrate` schema lists the same names; only `polecat` roles get worktrees.
- Lead roles are read-only orchestrators: they decompose, delegate, inspect and escalate, but
  never edit source or run `cargo_verify`. Mayor mode also strips direct write/Cargo-mutation
  tools from the host orchestrator.
- The forty specialists are read-only leaves on the lead model, with the same turn rule as
  `research`. Each is one entry in the one list, `crates/base/src/roles/specialists.rs` — its names,
  its pack kind, its prompt and its method — and starts with its own method
  ([docs/SKILLS.md](SKILLS.md) has every role, alias and method). Every pack carries
  `source_search` and `source_open`, so a specialist can pull a stored source it can cite;
  the field's lookups on top of that (`crs_search` and `contract_lookup` for the defense pack,
  `rdap_lookup` and `host_profile` for the OSINT pack, `edgar_filing` for the CFO pack, and so
  on); and `shell` and `escalate_blocker` last of all. A few packs carry the `skill` tool, so the
  specialist can load a second method, `budget-walk` most often. Every one works from public
  sources and puts a source next to every claim. A `shell` command waits for the user's approval
  under a specialist no less than under the root. A task's `model` overrides the lead model, as
  for any role.
- The retry cap counts automatic re-dispatches, not the first Refinery run (section 5).

- Maximum depth is clamped to `1..=8`; `max_refinery_retries` is clamped to at most 5.

---

## 4. Per-task `acceptance_filter` and worktree lifecycle

`acceptance_filter` is a **cargo test-name filter** (the same string you would pass to
`cargo test <filter>`). It is stored per Convoy task and copied into the Refinery candidate.
The Refinery:

1. Integrates all cleanly-merging candidate branches in `.loop-worktrees/_refinery`.
2. Runs the mandatory full `cargo_verify` (fmt + clippy/check + tests) there first.
3. Runs each non-empty `acceptance_filter` **in that worktree**, never on the host, with the
   same verifier. Any filter failure rejects the entire batch: no host fast-forward.
4. Bisects full-suite failures, then fast-forwards the host with `git merge --ff-only` only if
   the host HEAD is unchanged and the working tree is still clean.

Omit the filter when the full suite is sufficient. A filter is not a substitute for the full
suite; it is an additional per-task gate.

Worktree lifecycle:

- `create_task_worktree` refuses an existing branch or path; it never resets or deletes one.
  `.loop-worktrees/` is added to `<git-common-dir>/info/exclude` (local, not committed).
- Worker completion commits inside the worktree (`loop(task-N): isolated worker changes`) and
  moves the task to `ready_for_refinery`. Out-of-scope changed files escalate instead.
- No-changes workers have their empty worktree removed and the task marked completed.
- The Refinery removes only clean, already-merged **worktree directories** of landed candidates;
  candidate branches are not deleted by the Refinery.
- `/worktrees prune` removes clean + already-merged managed worktrees and merged
  `loop/task-*` branches. Dirty worktrees, unmerged branches and `_refinery` are preserved.
- Failed, cancelled, out-of-scope and exhausted-retry tasks keep their branch and worktree for
  inspection. Use `/worktrees` and `/convoy show` to find them; never force-remove them just to
  unblock a guard.

---

## 5. Attempts, retry fencing, cancellation, escalation

**Attempt fencing.** Each task has a monotonic `attempt`. `claim_ready_wave` bumps it under the
write lock before launching; dispatch binds `(convoy_id, task_id, attempt, subagent_id)`. All
completion/failure/escalation/Refinery updates check that fence. A late callback from a
superseded worker is reported as stale and performs **no** commit, escalation, dispatch or
Refinery action. Persistence failures leave in-memory state unchanged (write-ahead candidate).

**Refinery retries.** Every `ready_for_refinery` task with a branch gets one normal Refinery
attempt regardless of the budget. The counter increments on rejection and bounds **automatic
re-dispatches after a rejection**, not the initial attempt: with the default `2` a task can be
verified up to three times (initial + two fix-up dispatches) before escalation. With
`max_refinery_retries = 0` the single normal Refinery attempt still runs; if it is rejected, the
task escalates with zero automatic re-dispatches. A requeue records the rejection diagnostics as structured feedback on the task, bumps `attempt`, clears stale branch/worktree/commit pointers and archives the old
pointers in `Convoy.history`. The feedback is rendered in its own section of the worker's packet
rather than appended to the prompt: a packet clips its instructions to 512 characters keeping the
first 511, so an appended note was always truncated away before the worker could read it. When the
budget is exhausted (including `0`) the task becomes
`escalated` and an escalation is recorded with the preserved branch; automatic retries never recurse
back into the Refinery.

**Structured blocked results.** A Convoy worker that ends with `status: "blocked"` in its `[[WORKER_RESULT]]` section is escalated at the current attempt fence. It does not commit remaining worktree edits, advance dependencies, enter the Refinery, or dispatch a next wave; its branch/worktree are preserved for diagnosis. `worker_report` evidence records a committed worker result, while `landed` evidence is recorded only for an actual host fast-forward. See [ONE_SWARM_FOUNDATION.md](ONE_SWARM_FOUNDATION.md).

**Restart recovery.** On startup, tasks still `running` are requeued to `pending` with a bumped
attempt, history entry and cleared worker pointers. The advancement locks are process-local and
reset, but the pause flag is durable: a Convoy that was paused is still paused after a restart
(section 2). There is no automatic startup scan, no SQL database and no background daemon. Nothing
is auto-dispatched or auto-refined after a restart — review with `/convoy show <id>` and dispatch
or resume explicitly via `/convoy dispatch <id>` or `/swarm resume <id>`.
**Cancellation.** Signals are idempotent:

```text
/tasks cancel 12         # one delegated subagent
/tasks cancel all        # every active/queued worker
delegate_task(action:"cancel", task_id:12)
```

Typed cancellation is processed before any Git/DAG side effect: the Convoy task is set back to
`pending`, `subagent_id` cleared, and an artifact note records that the worker was cancelled.
The branch and worktree are preserved; there is no escalation, commit, Refinery run or next-wave
dispatch. Cancellation is not a success state. `/tasks` shows `queued|running|completed|failed|cancelled`.

**Escalation.** Workers call `escalate_blocker(summary, details, options?)` when a contract
conflicts with reality. It records subagent/Convoy/task/branch context and immediately ends the
worker turn. Refinery conflicts, launch failures, commit failures, host fast-forward skips and
exhausted retries also record escalations. Operators resolve them as follows:

```text
/escalations                                  # unresolved only
/escalations all                              # include resolved
/escalations resolve 7 --requeue "Split the out-of-scope commit; keep only docs in task A."
```

`--requeue` is **not** a generic retry for a `running` task. It requires an unresolved escalation
whose referenced task is still `escalated` and at the recorded attempt (legacy attempt-0 records
only need `escalated`); an already-resolved record, a task in another state, or a stale attempt
fails the whole resolve without mutating either record or task. A stale-attempt error shows both
numbers (`stale attempt N (current attempt M)`); always take the escalation id from `/escalations`
and confirm the current state/attempt with `/convoy show <convoy-id>` before requeueing. If the
record has no live task target, it resolves without requeueing. On success, the decision is appended
to the task prompt, the attempt is bumped, old branch/worktree/commit pointers are archived in
`Convoy.history`, and the Convoy is dispatched again. Without `--requeue`, the record is just
resolved and the task stays halted for manual repair.

---

## 6. Persistence health and safe troubleshooting

Every Convoy mutation writes a complete candidate snapshot atomically (temp file + fsync +
rename + parent fsync) under a 32 MiB cap; in-memory state is installed only after the write
succeeds. A sticky write error fails all mutating and JSON actions with a visible health line.
Concurrent harnesses are excluded by `convoys.lock`.

```text
swarm_orchestrate(action:"health", json_output:true)
```

Read-only diagnostics:

```bash
ROOT=$(git rev-parse --show-toplevel)
COMMON=$(cd "$ROOT" && git rev-parse --git-common-dir)
git -C "$ROOT" status --porcelain=v1
ls -la "$COMMON/loop"
git -C "$ROOT" worktree list --porcelain
```

| Symptom | Safe response |
| :--- | :--- |
| `convoy state is MEMORY-ONLY (not durable)` | Restart normally (`cargo r --release` / `just run`) with a real `.env.toml` so `AgentLoop::from_env` installs the durable store. Do not use mutating/JSON actions in memory-only mode. |
| `[convoy persistence: FAILED ... write(s)]` | Check `health` for `last_error`, disk space and permissions on `<common>/loop`. The failed mutation was not installed; fix the cause and retry the action. |
| `convoy persistence already bound ... cannot rebind` | One harness already owns this repo in the process; use a separate process only after the first shuts down. |
| Startup fails on corrupt/unsupported `convoys.json` | The file was left untouched. Back it up before any decision: `cp -p -- "$COMMON/loop/convoys.json" "$COMMON/loop/convoys.json.bak.$(date +%s)"`. Only after explicit sign-off that live state may be lost, move the backed-up file aside and restart; a fresh v1 snapshot is created. Never delete it outright. |
| `repo is locked by another harness` | Find the other process and shut it down with `/q`; wait for the advisory lock to release. Never delete `convoys.lock`. |
| Tasks mysteriously `pending` after a crash | Expected: `running` tasks were requeued with a new attempt. Review `/convoy show <id>`, confirm the host is clean, then `/convoy dispatch <id>`. |
| Stale worker message `[git: ignored stale worker ...]` | Expected fencing of an old generation; no state was mutated. Inspect `/convoy show` before re-dispatching. |

---

## 7. Refinery journal, backup refs and recovery

Journal phases are `integrating` → `verified` → (`rejected` | `landed`). The journal records
`base_sha`, `verified_sha`, requested and verified candidates, diagnostics, any backup ref and
the persisted outcome. `integrating` is written **before** worktree/ref mutation; `verified`
after the full suite; `rejected` on acceptance failure; `landed` only after host fast-forward
and prune. Corrupt, oversized or unsupported journals fail closed and are never overwritten by
the loader.

Diagnose (read-only):

```bash
ROOT=$(git rev-parse --show-toplevel)
COMMON=$(cd "$ROOT" && git rev-parse --git-common-dir)
ls -la "$COMMON/loop/refinery.json" "$COMMON/loop/refinery.lock"
git -C "$ROOT" status --porcelain=v1
git -C "$ROOT" show-ref --verify refs/heads/loop/refinery || true
git -C "$ROOT" log --oneline --decorate HEAD..refs/heads/loop/refinery || true
git -C "$ROOT" for-each-ref --format='%(refname) %(objectname)' refs/loop/refinery-backups/
git -C "$ROOT/.loop-worktrees/_refinery" status --porcelain=v1 2>/dev/null || true
```

Recovery is explicit: it never runs at startup or on worker completion; the next `/refinery
<convoy-id>` call examines the journal before touching any ref. Fix the host state first. Outcome
replay is limited to the same full candidate identity (label, branch, worktree, acceptance filter)
or an empty candidate queue; a different Convoy does not inherit a previous outcome. That replay
guard is not a permanent block: an explicit call for a different batch backs up and advances a stale
tip already contained in host HEAD, then integrates the new batch from scratch. Fail-closed host,
worktree and base guards still apply.

| Journal state / message | Recovery |
| :--- | :--- |
| `verified` with tip at `verified_sha` | Rerun `/refinery <id>` for the same batch (or an empty queue): only acceptance filters + guarded fast-forward are repeated; the full suite is not re-run. A different batch verifies fresh. |
| `rejected` with unchanged tip and same candidate set | For the same batch (or empty queue), the persisted rejection outcome is replayed; no verification or fast-forward occurs. Resolve the escalation before re-dispatching that task rather than forcing a re-run. A different batch is not replayed: on the next explicit `/refinery <id>`, a stale tip is backed up and reset (when the journal base still matches host HEAD) and the new batch verifies normally. |
| `landed` journal from an earlier batch (host has moved on) | Not a permanent blocker. An explicit `/refinery` for a different Convoy does not replay the old outcome: if the journalled verified commit and the old `loop/refinery` tip are already contained in host HEAD, the tip is archived in `refs/loop/refinery-backups/` and advanced to HEAD before the new batch runs. If the tip is not contained in HEAD, or a `landed` journal's SHA is missing from HEAD, inspect and land it deliberately; never delete the branch. |
| `integrating` or stale/superseded journalled tip | The current tip is preserved in `refs/loop/refinery-backups/<phase>-...` only after host and `_refinery` worktrees validate clean, then reset to the journal base. Rerun `/refinery <id>`. Inspect backup refs with the `for-each-ref` command above. |
| `Unlanded loop/refinery commits exist; merge that branch into HEAD before retrying.` (no journal) | Legacy/unjournalled tip: inspect `git log`/`git diff`, then from a clean host land it deliberately, e.g. `git -C "$ROOT" merge --ff-only loop/refinery` when it is a fast-forward. Never delete the branch. |
| `host HEAD moved ... while Refinery was verifying` or `host working tree became dirty` | No reset/stash was performed. Commit or deliberately stash your host changes (`git -C "$ROOT" stash push -m "before loop refinery"`), confirm `git status --porcelain` is empty, then rerun `/refinery <id>`. The journal stays `verified`. |
| `dirty refinery worktree ... (preserved)` | Inspect `git -C "$ROOT/.loop-worktrees/_refinery" status --porcelain=v1` and `diff`; commit or intentionally stash that work there. Do not `checkout -B`/reset over it. |
| `corrupt Refinery journal ... left untouched` | Back it up first: `cp -p -- "$COMMON/loop/refinery.json" "$COMMON/loop/refinery.json.bak.$(date +%s)"`. Do not edit it in place. Only after sign-off, move the backed-up file aside and start a fresh batch; the old verified commit remains on `loop/refinery` and in backup refs. |
| `held process lock fails before any mutation` | Another Refinery process owns `refinery.lock`; let it finish (or shut down its harness with `/q`). Never remove the lock file. |

To inspect a preserved commit from a backup ref (read-only), use `git -C "$ROOT" show <sha>`
or `git -C "$ROOT" log --oneline <sha> -5`, then decide whether to merge it with `--ff-only`.
Any rejection/fix-up loop stays bounded: automatic fix-up re-dispatch while the budget remains, then
resolution of the recorded escalation; never branch deletion.

---

## 8. Shutdown and handoff

Use `/q` (`:q`, `/quit`, `/exit`, `ZQ`) for a clean exit. The harness then:

1. clears the TUI swarm job sink and drains outstanding swarm jobs with a 2 s bound (aborting stragglers);
2. signals all active/queued subagents and drains them with a 2 s bound;
3. shuts down MCP child processes (3 s per-client bound);
4. commits the session token/cost summary and releases the Convoy repo lock on drop.

Run these final checks before handing off:

```bash
ROOT=$(git rev-parse --show-toplevel)
git -C "$ROOT" status --porcelain=v1
git -C "$ROOT" worktree list --porcelain
```

Then report: Convoy IDs and task states, escalation IDs still unresolved, preserved
branches/worktrees, last Refinery SHA, and any persistence `health` error. Never include
real API keys or raw credential file contents in the handoff.
