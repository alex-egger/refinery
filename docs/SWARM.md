# Swarms, ProofPatch, Loop Lab, and the headless JSON facade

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

| `/convoy dispatch ID` | `action:"dispatch"` | Launch the next dependency-ready, path-disjoint wave |
| `/refinery ID [--no-prune]` | `action:"refinery"` | Verify, run acceptance filters, fast-forward host, prune clean worktrees |
| `/escalations [all]` / `/escalations resolve ID [--requeue] …` | `action:"escalations"` / `"resolve_escalation"` | Review and resolve blockers |
| `/worktrees` | `action:"worktrees"` / `"health"` | Inspect managed worktrees and Convoy persistence health |

**One Swarm foundation:** optional task contracts and autonomy envelopes persist in v1-compatible Convoy snapshots. Launch-time inheritance caps depth, turns, delegation, and write scope; deterministic tool packs remove orchestration tools when forbidden. Bounded task packets carry contract/dependency context, while structured worker results keep raw prose out of downstream prompts. Blocked workers escalate without advancing the DAG, and deduplicated `worker_report`/`landed` receipts distinguish worker commits from verified host fast-forwards. See [docs/ONE_SWARM_FOUNDATION.md](ONE_SWARM_FOUNDATION.md) for the JSON contract, exact semantics, and remaining roadmap boundaries.


**Supervised autonomous operation:** Automatic wave advancement and Refinery progression are event-driven and serialized per Convoy under an in-memory advancement lock (`src/swarm/runtime/scheduler.rs`). Operators and orchestrators govern execution via `/swarm scheduler [ID]`, `/swarm pause ID`, and `/swarm resume ID` (alias `/swarm start ID`) or `action: "scheduler"` (`scheduler_action: "status" | "pause" | "resume" | "start"`). Pausing halts new automatic claims and automatic Refinery starts for that Convoy while allowing in-flight Polecat workers to finish; manual Refinery (`/refinery ID` or `action: "refinery"`) remains available. Resuming or manually dispatching (`/convoy dispatch ID`) drives ready work. Supervisor state is strictly process-local in memory per Convoy—there is no durable pause state, no SQL database, and no standalone daemon. On harness restart, tasks left running are requeued to pending and must be explicitly dispatched or resumed; there is no automatic startup scan.

See [docs/SWARM_RUNBOOK.md](SWARM_RUNBOOK.md) for roles, retry fencing, supervisor controls, recovery commands, and safety rules.

## ProofPatch: verified change contracts and RSI benchmarks

ProofPatch compiles a narrow TOML change contract into a real Convoy, runs it in an isolated worktree through `/proofpatch run <spec.toml>`, and emits conservative evidence. With the default `allow_host_commit = false`, completion waits for explicit `/refinery <convoy-id>` approval; worker completion is never reported as verified landing.

```bash
cargo run --locked -- proofpatch compile benchmarks/proofpatch/minimal.toml
cargo run --locked -- proofpatch bench benchmarks/proofpatch/suite.toml
just proofpatch-bench
```

The deterministic contract suite exercises schema rejection, manual-versus-automatic landing policy, evidence binding, and regression expectations without providers or credentials. It is the RSI foundation, not yet an agent/model quality benchmark. See [docs/PROOFPATCH.md](PROOFPATCH.md) for the contract, evidence truth table, CLI, and roadmap.
## Loop Lab: agent-backed engineering benchmarks

Loop Lab runs candidate prompts, models, or harness builds against immutable failing-code fixtures. It independently checks initial failure, final acceptance, and changed-file scope, then saves patches, logs, telemetry, and cost evidence under `target/loop-lab/`.

```bash
just lab-test   # deterministic, no provider or credentials
just lab-smoke  # two provider-backed trials; uses the cheap candidate ceiling
refinery lab run benchmarks/loop-lab/suite.toml --candidate benchmarks/loop-lab/cheap.toml
refinery lab compare baseline.json candidate.json --max-cost-increase-percent 10
```

Comparisons bind suite, fixture, and executor identity, fail on verified-rate regressions or scope violations, and fail closed when an enforced cost comparison lacks provider-reported cost. See [docs/LOOP_LAB.md](LOOP_LAB.md) for artifacts, evidence semantics, safety boundaries, and current limitations.


## Headless JSON Control Facade (`refinery swarm --headless`)

For automation, CI, and external scripting, `refinery` provides a thin, short-lived headless JSON control facade:

```bash
# Direct JSON argument
refinery swarm --headless '{"action": "list"}'
refinery swarm --headless '{"action": "health"}'
refinery swarm --headless '{"action": "show", "convoy_id": "convoy-1"}'
refinery swarm --headless '{"action": "status"}'   # includes build/source provenance

# Read JSON payload from stdin
cat request.json | refinery swarm --headless -
echo '{"action": "formulas"}' | refinery swarm --headless -
```

`refinery headless` is the same command under its own name, and everything after `--headless` is
the payload, so `refinery swarm --headless --help` prints the facade's own page. `refinery swarm`
without `--headless` opens the terminal UI in the swarm state instead
([docs/CLI.md](CLI.md)).

### Output Contract
- **stdout**: Contains exactly one machine-readable JSON value (success payload or structured error) and zero chatter.
- **stderr**: Receives operational diagnostics, warnings, and human-readable error summaries.
- **Exit code**: `0` on success; non-zero (`1`) on invalid arguments, JSON syntax errors, unsupported actions, or execution failure.
- **No-arg invocation**: Running `refinery` without arguments preserves normal, fast interactive TUI startup.

### Safe Short-Lived Operations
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

### Lifecycle Limits & Rejected Actions
A short-lived process cannot sustain background workers. Actions requiring a live runtime are explicitly rejected with a structured JSON error (`"requires_live_runtime": true`):
- `dispatch`: Requires the interactive or long-lived host to orchestrate background worker tasks.
- `refinery`: Requires the live host to perform multi-branch test-flight verification, merge bisects, and fast-forwards.
- `resolve` / `resolve_escalation`: Requires the live host to resume and dispatch tasks.
- Live supervisor controls (`pause` / `resume` / `start`): Require a live runtime to steer active background execution loops.
- `create` / `formula` without `dispatch: false`: Defaults to immediate dispatch, which requires a live runtime. Pass `"dispatch": false` for offline Convoy staging.

