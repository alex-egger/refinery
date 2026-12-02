# Loop Lab

Loop Lab is the agent-backed evaluation layer above ProofPatch. It runs immutable coding fixtures in independent temporary Git repositories, then compares candidate results with a baseline. The current executor is sequential and bounded.

**Provider-backed runs can cost money. The offline test suite uses fake workers and makes no provider calls.**

## Quickstart

```bash
# Offline: fixtures, runner, comparator, scope gates, and fake-agent integration tests
just lab-test

# Provider-backed: two tiny fixtures, one trial each
cargo run --locked -- lab run benchmarks/loop-lab/suite.toml \
  --candidate benchmarks/loop-lab/cheap.toml
```

`benchmarks/loop-lab/suite.toml` contains two independent Rust fixtures with initially failing tests. `cheap.toml` is an example candidate, not a claim that one model is superior.

By default a run writes `target/loop-lab/<run-id>/run.json`. Select an exact new or empty artifact directory with `--output-dir`:

```bash
cargo run --locked -- lab run benchmarks/loop-lab/suite.toml \
  --candidate benchmarks/loop-lab/cheap.toml \
  --output-dir target/loop-lab/my-baseline
```

The command prints one JSON envelope containing the report and artifact paths. A trial failure produces a completed evidence report but a nonzero exit status.

## Compare baseline and candidate

```bash
cargo run --locked -- lab compare \
  target/loop-lab/my-baseline/run.json \
  target/loop-lab/my-candidate/run.json

# Optional: allow at most 10% higher cost per verified patch
cargo run --locked -- lab compare baseline.json candidate.json \
  --max-cost-increase-percent 10
```

Comparison requires the same suite fingerprint, case/repetition coverage, fixture content digest and base commit, and executor. Harness source and Git identity are recorded so intentional harness changes can be evaluated. Incomplete, host-mutating, or structurally invalid reports are rejected.

A passing gate means **no measured pass-rate regression, no candidate scope violation, and no enforced cost-budget violation**. It does not mean the candidate improved. Inspect rate deltas, latency, tokens, retries, and raw artifacts before promotion.

With an enforced cost ceiling, unknown provider cost fails closed. Cost per verified patch is the cost of **all completed trials**, including failed attempts, divided by verified trials. It is unavailable when no trial verifies or any completed trial lacks provider-reported cost.

## Suite and candidate contracts

A suite has `schema_version = 1`, a name, repetition count, per-process timeout, total configured cost ceiling, and a bounded list of cases. Each case names a safe relative fixture template, goal, allowed paths, and optional Cargo test filter. There are no arbitrary shell acceptance commands.

A candidate has a name, model, maximum turns, optional model-token ceiling, per-trial cost ceiling, and optional prompt suffix. The runner rejects a plan whose worst-case configured per-trial ceilings exceed the suite's total ceiling.

Unknown TOML or JSON fields are rejected. Digests are stable but non-cryptographic; they are drift detection, not signatures.

## What counts as verified

Every condition is independently checked by the parent:

1. Acceptance was executed against the pristine fixture and failed.
2. A fresh fixture-rooted worker subprocess returned canonical terminal status `completed`; structured `blocked` output is rejected.
3. Acceptance was executed again and passed.
4. The fixture contains at least one tracked, untracked, or deleted-file change relative to its immutable snapshot.
5. Every changed path is within `allowed_paths`.
6. Snapshot, symlink, binary/oversize-file, secret-path, and truncated-patch checks are clean.

Worker summaries and worker-reported changed files are not proof. Generated `target/` contents and `.git` internals are excluded. Secret files are not copied into patch artifacts.

## Artifacts

```text
<run-dir>/
  run.json
  <case>-r<trial>/
    repo/                 # disposable independent Git fixture
    artifacts/
      patch.diff
      initial-acceptance.log
      final-acceptance.log
      agent-stdout.json
      agent-stderr.log
```

The run record includes candidate/build identity, fixture digest and base commit, head commit, changed/off-scope paths, acceptance commands and exit codes, bounded log paths, model/token/cache/cost telemetry, retries, turns, duration, and failure reasons. Metrics that the provider or worker cannot substantiate remain unknown or zero with explicit reporting counts.

The host repository must not gain tracked or visible untracked changes. Ignored `target/` artifacts are allowed. No host patch is committed or landed.

## Safety and current limits

- Production commands use explicit argument vectors, never a shell. Unix subprocess groups are killed on exit or timeout; output is bounded.
- Trials run sequentially in the first release. Provider-backed runs are opt-in and can spend money; `just lab-smoke` is not part of the default verification gate.
- Existing host configuration may supply credentials through normal environment discovery. Credentials and raw environment files are never written to run records.
- Repetitions expose variability but small samples are not statistical proof. Compare identical fixtures and use larger repeated runs before consequential routing decisions.
- Acceptance is currently Cargo-test-oriented. Model quality, actual provider availability, and statistical confidence are not simulated by the offline suite.
- A nonzero run or comparison exit status still leaves evidence for inspection. `lab-agent` is an internal bridge, not a stable end-user interface.

The offline suite uses fake workers and real fixture acceptance commands. Provider-backed execution is implemented but was not exercised by the automated tests.
