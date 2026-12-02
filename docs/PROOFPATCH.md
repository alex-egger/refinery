# ProofPatch: bounded changes with evidence

ProofPatch is a local-first vertical slice over the existing Convoy supervisor. It turns a small, versioned change contract into an isolated implementation task and projects durable Convoy/Refinery state into an evidence report.

It is deliberately **not** an unattended AI software company. Its default endpoint is a branch awaiting human approval.

## Contract

```toml
schema_version = 1
title = "Repair parser"
goal = "Upgrade the parser and repair all breaking call sites"
allowed_paths = ["src/parser", "tests/parser"]
max_turns = 120
allow_host_commit = false

[acceptance]
test_filter = "parser::tests" # optional additional gate after the full suite
```

Only controls enforced by the runtime are accepted. In particular, v1 rejects arbitrary shell acceptance commands, token/USD ceilings, and wall-clock deadlines rather than pretending to enforce them. Paths are normalized relative scopes; absolute paths, traversal, wildcards, `.git`, and credential/config files are rejected.

The worker contract requires `cargo fmt`, `cargo check --all-targets`, and the full `cargo test` suite. `test_filter` adds a focused Cargo test gate in Refinery; it never replaces the full suite.

## Run

Compile without credentials or Convoy persistence:

```sh
cargo run --locked -- proofpatch compile benchmarks/proofpatch/minimal.toml
```

Create a durable, undispatched Convoy:

```sh
cargo run --locked -- proofpatch create path/to/change.toml
```

Execute through the interactive supervisor:

```text
/proofpatch run path/to/change.toml
```

The command uses the existing isolated-worktree worker, completion, retry, and Refinery machinery. With the default `allow_host_commit = false`, automatic Refinery cannot fast-forward this task. After inspecting the worker branch and evidence, explicitly approve verification and landing:

```text
/refinery <convoy-id>
```

A mixed Convoy can contain automatic and manual tasks; automatic Refinery excludes the manual tasks. Headless `proofpatch create` does not dispatch agents and does not pretend that a short-lived CLI supervisor can finish live work.

Inspect evidence:

```sh
cargo run --locked -- proofpatch evidence <convoy-id> --spec path/to/change.toml
```

## Evidence semantics
`scope_checked` is deliberately `false` in schema v1: Convoy does not persist a changed-file inventory, so the report cannot independently attest the final diff’s scope. `verified` describes the landed verification gate and matching contract, not an independent diff or provenance audit.


| Durable state | Report status | `landed` | `verified` |
|---|---|---:|---:|
| Pending/running work | `pending` / `running` | no | no |
| Worker committed; manual approval required | `awaiting_landing_approval` | no | no |
| Automatic candidate ready | `awaiting_refinery` | no | no |
| Completed task without a matching landed receipt | `completed_unverified` | no | no |
| All tasks have matching landed receipts, but no spec was supplied | `landed` | yes | no |
| All tasks landed and the supplied spec matches the durable contract | `landed` | yes | yes |

A changed title, goal, path scope, turn limit, acceptance contract, filter, or landing policy prevents `verified = true`. Worker prose is never treated as verification.

The spec fingerprint is a semantic `fnv1a64` label over normalized contract data. It is useful for deterministic drift detection, not authentication. Reports are unsigned projections of current durable state, not cryptographic attestations.

Current reports do not persist the complete base/head revisions, changed-file inventory, per-command output, build/model identity, or per-Convoy token/USD ledger. `scope_checked = true` means that matching landed receipts passed the existing scope-guarded landing path; it is not an independent diff audit.

## RSI benchmark foundation

Run the committed contract suite:

```sh
cargo run --locked -- proofpatch bench benchmarks/proofpatch/suite.toml
# or
just proofpatch-bench
```

The suite is deterministic, credential-free, and performs no model, network, Git-worktree, or host-landing work. Cases cover:

- safe manual and automatic contract compilation;
- rejection of unenforced controls;
- the manual-approval evidence state;
- landed evidence bound to a matching spec.

Each outcome records stable ordering, pass/fail, elapsed microseconds, zero model cost/tokens, zero retries, and the explicit executor label `contract_v1`. Latency is observational and never determines correctness.

This is the first regression substrate for recursive self-improvement, **not an agent-quality benchmark**. A later `agent_v1` executor must run real repository fixtures through isolated Convoys and compare verified accepted patches, scope violations, human corrections, cost, latency, retries, and stalls. Those metrics must come from durable execution records rather than model self-reports.

The improvement loop is:

1. Turn each real failure into a versioned contract case.
2. Keep the deterministic suite in every release gate.
3. Add agent-backed fixtures with explicit budgets and deadlines.
4. Compare candidates against immutable baselines using the same evidence semantics.
5. Promote changes only when verified quality improves without hiding cost or safety regressions.
