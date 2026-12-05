# One Swarm Foundation

This document describes the first **implemented** One Swarm vertical slice. It is intentionally narrower than the longer-term objective graph, adaptive routing, SQL, and remote-UI roadmap. Concurrent interactive tabs and basic `/context` introspection already exist in the host TUI (see [README.md](../README.md)); they are host features, not part of this Convoy foundation.

## Task contracts

`swarm_orchestrate(action:"create")` accepts an optional contract on each task:

```json
{
  "id": "auth-tests",
  "title": "Add authentication integration tests",
  "prompt": "Cover expired and malformed credentials.",
  "role": "polecat",
  "touch_paths": ["tests/auth.rs"],
  "acceptance_filter": "auth",
  "contract": {
    "objective": "Prove invalid credentials cannot create a session.",
    "acceptance": [
      "Expired credentials are rejected.",
      "Malformed credentials produce a structured error.",
      "Existing valid-login coverage remains green."
    ]
  },
  "autonomy": {
    "max_depth": 2,
    "may_delegate": false,
    "max_turns": 40
  }
}
```

Omitted contracts remain backward-compatible: the objective defaults to the task title and acceptance defaults to the `acceptance_filter`, when present. Existing v1 Convoy snapshots load without the new fields and use the same fallback through `effective_contract()`.

Contracts are compiled into the worker prompt. They do not replace executable verification: `acceptance_filter` and the Refinery remain authoritative gates.

## Autonomy inheritance

Autonomy is enforced at launch, not merely attached as metadata:

- Effective depth is narrowed by the parent, requested envelope, runtime configuration, role, and the hard ceiling of eight.
- Leaf roles never gain delegation, regardless of an envelope requesting it.
- An explicit child envelope cannot widen its parent's depth, delegation permission, or turn cap.
- The child's actual launch turn allocation becomes its frozen descendant cap.
- A lead with `may_delegate: false` receives the read-only research tool pack; `delegate_task` and `swarm_orchestrate` are not mounted.
- Convoy `touch_paths` become the mutation worker's owned scope in addition to the existing DAG conflict checks.
- Legacy task-local contexts retain their depth ceiling when creating Convoys, even if they predate explicit envelopes.

Root sessions without an explicit parent retain configured defaults. These rules supplement rather than replace worktree, host-write, and snapshot guards.

## Deterministic tool packs

The Tool-Pack Compiler is a pure mapping from `(role, depth, max_depth, may_delegate)` to a stable native-tool name set:

| Pack | Selected for |
| :--- | :--- |
| Lead | Orchestration-capable lead roles below their depth ceiling with delegation allowed |
| Polecat | Mutation-capable roles |
| Research | Read-only roles and orchestration roles at/above their ceiling or denied delegation |
| Analyst | `analyst` |
| OSINT | `osint` |
| Quant | `quant` |
| Defense | `defense` |
| Cyber | `cyber` |
| Drone | `drone` |
| Manufacturing | `manufacturing` |
| Geopolitics | `geopolitics` |
| Hardware | `hardware` |
| Legal | `legal` |
| CFO | `cfo` |

The eleven specialists are read-only leaves, each with its own pack and its own method
([docs/SKILLS.md](SKILLS.md)). Every one carries `shell`, for a script over the workspace's data or
a scanner that is already installed, and a `shell` command asks the user every time: a
specialist's no less than the root's.

| Pack | Native tools |
| :--- | :--- |
| Analyst | `read_directory`, `read_file`, `grep`, `csv_profile`, `web_fetch`, `shell`, `escalate_blocker` |
| Quant | `read_directory`, `read_file`, `grep`, `csv_profile`, `web_fetch`, `docs_search`, `shell`, `escalate_blocker` |
| Manufacturing | The `Quant` tools |
| OSINT | `read_directory`, `read_file`, `web_fetch`, `docs_search`, `dns_lookup`, `tls_cert`, `http_headers`, `pdf_read`, `shell`, `escalate_blocker` |
| Defense | `read_directory`, `read_file`, `pdf_read`, `csv_profile`, `web_fetch`, `docs_search`, `shell`, `escalate_blocker` |
| Drone | The `Defense` tools |
| Geopolitics | The `Defense` tools |
| Cyber | `read_directory`, `read_file`, `grep`, `csv_profile`, `dns_lookup`, `tls_cert`, `http_headers`, `web_fetch`, `docs_search`, `shell`, `escalate_blocker` |
| Hardware | `read_directory`, `read_file`, `grep`, `csv_profile`, `pdf_read`, `web_fetch`, `docs_search`, `shell`, `escalate_blocker` |
| Legal | The `Hardware` tools |
| CFO | The `Hardware` tools |

The existing subagent builders preserve their public signatures. MCP server behavior and per-request model overrides are unchanged; lazy MCP schema loading is not yet implemented.

## Bounded task packets and worker results

Convoy prompts are rendered from a deterministic `TaskPacket` and `ContextManifest`:

- bounded task fields and acceptance criteria;
- sorted/deduplicated context entries;
- bounded upstream dependency summaries;
- a 6,000-character rendered-prompt cap;
- preservation of task instructions, executable filters, and the result contract while dependency prose is discarded first.

Workers are asked to end with:

````text
[[WORKER_RESULT]]
```json
{
  "status": "complete",
  "summary": "Added focused credential coverage.",
  "findings": ["Expired tokens now fail before session creation."],
  "changed_files": ["tests/auth.rs"],
  "verification": "cargo test auth: 12 passed"
}
````

The last marker in a 32 KiB tail window wins. Fields and lists are bounded, missing fields default, and unknown fields are ignored. Invalid or missing structured output falls back to bounded prose extraction; malformed structured output does not make an otherwise successful process fail.

Raw worker output remains available through `delegate_task(action:"result")`. JSON manifests and `summary_only` output prefer the structured summary. Convoy dependency prompts receive only the bounded artifact summary.

### Blocked is not completion

For a Convoy-assigned worker, `"status": "blocked"` records a worker-fenced escalation and preserves its branch/worktree. It does **not** commit remaining edits, mark the task complete, enqueue Refinery work, or dispatch dependents. Standalone delegated tasks still return a structured blocked result to their caller without inventing Convoy state.

## Evidence receipts

Each task retains at most 32 deduplicated receipts:

- `worker_report`: a completed, cancellation-unblocked worker outcome. A commit SHA here identifies the worker commit; it does not imply landing.
- `landed`: recorded only after the Refinery's host base still matches and the host branch fast-forwards to the verified merge SHA.

Receipt writes remain inside existing generation-fenced mutations. Stale, cancelled, blocked, rejected, and verified-but-not-fast-forwarded outcomes do not produce landed evidence. `/convoy show` displays a compact evidence count and last receipt kind; JSON output includes the full receipts.

## Current boundaries

Implemented here: persisted contracts/envelopes/receipts, inheritance enforcement, deterministic role tool packs, bounded Convoy packets, structured results, blocked/evidence semantics, per-Convoy supervisor controls (`/swarm scheduler [ID]`, `pause`, `resume`/`start`, and `action: "scheduler"`) with event-driven serialized advancement locks and pause-gated wave/Refinery triggers in the live harness, and a thin offline-safe headless CLI facade (`refinery swarm`).

Host-side concurrent tabs own independent turns, histories and budgets; `/context` / `/tokens` reports honest local token estimation across assembled system prompt, tool schemas (native and active MCP breakdown), message distribution, compaction/tombstone counts, and largest contributors. Root MCP schemas can be narrowed via `[swarm] root_mcp_exposure` (MCP child process startup remains eager).

Supervisor state is process-local per Convoy in memory: pause allows in-flight work to finish while halting new automatic claims and automatic Refinery starts; manual Refinery remains available; manual dispatch is an explicit resume. Restart recovery requeues running tasks and requires explicit manual dispatch or resume. There is no durable pause state, no automatic startup scan, and no background daemon.

Still roadmap work: lazy MCP discovery, arbitrary logical objective graphs, global cross-repo autonomous scheduling, background daemons, durable supervisor/pause state, SQL persistence, remote HTTP control planes, and Dioxus/web interfaces.
