# Loop Lab

Loop Lab is the agent-backed evaluation layer above ProofPatch. It runs immutable coding fixtures in independent temporary Git repositories, then compares candidate results with a baseline. The current executor is sequential and bounded.

**Provider-backed runs can cost money. The offline test suite uses fake workers and makes no provider calls.**

## Quickstart

```bash
# Offline: fixtures, runner, comparator, scope gates, and fake-agent integration tests
just lab-test

# Provider-backed: two tiny fixtures, five repetitions each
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

## Baselines that survive a `cargo clean`

A report under `target/` is gone the next time the build tree is cleaned, so a baseline used to be something you carried around by hand. The ledger is an append-only JSON Lines file outside the build tree, beside the memory file. Record a run under a name once, and compare against that name later from anywhere:

```bash
# Name a run.
cargo run --locked -- lab ledger record target/loop-lab/my-baseline/run.json \
  --name main

# What is recorded, and where.
cargo run --locked -- lab ledger list

# Compare against the name instead of a path.
cargo run --locked -- lab compare --baseline main target/loop-lab/my-candidate/run.json
```

The ledger is append-only: re-pointing a name adds a line and the newest line for that name wins, so what a name meant last month is still in the file. Recording over an existing name is refused unless you pass `--replace`, so a typo cannot silently move a baseline somebody else is comparing against. `--ledger PATH` puts the file somewhere else — a tracked path, if a team wants to share baselines.

## Compare baseline and candidate

```bash
cargo run --locked -- lab compare \
  target/loop-lab/my-baseline/run.json \
  target/loop-lab/my-candidate/run.json

# Optional: allow at most 10% higher cost per verified patch
cargo run --locked -- lab compare baseline.json candidate.json \
  --max-cost-increase-percent 10
```

Comparison requires the same suite fingerprint, case/repetition coverage, fixture content digest and base commit, and executor. Incomplete, host-mutating, or structurally invalid reports are rejected.

### Attribution is enforced, not diagnosed

A delta is only the candidate's if nothing else moved. Two things are therefore refused:

- **Two runs of the same candidate configuration.** There is no change to attribute a delta to, and reporting run-to-run noise as a result is the failure this gate exists to prevent. This is rejected outright.
- **Two runs built differently.** The delta belongs to the build as much as to the candidate, so the comparison fails closed with `attribution = unattributable`. `--allow-unattributable` compares anyway and still reports the attribution as unattributable; asking for it does not make the delta the candidate's.

### Significance decides the gate

Trials are paired — both runs execute the same case at the same repetition against the same fixture — so the comparison uses McNemar's exact test over matched pairs, with no normal approximation. Two proportions treated as independent samples would call a difference significant that the pairing alone explains.

A falling verified rate is recorded as an observation and named in `new_regressions`. It fails the comparison only when the matched pairs say it is more than chance, which is what `significant_regressions` lists. A single lost trial out of four is exactly what chance produces; failing on it is how a good candidate gets thrown away.

`verdict` is `improved`, `regressed`, or `inconclusive`. **A passing gate is not an improvement.** A pass with `inconclusive` means no harm was shown, not that anything got better. Use `--alpha P` to change the level from its 0.05 default.

With four matched pairs nothing can be significant at 0.05, at any split: the most lopsided outcome possible is p = 0.125. This is why the suite runs five repetitions per case rather than one.

### Cost

With an enforced cost ceiling, unknown provider cost fails closed. Cost per verified patch is the cost of **all completed trials**, including failed attempts, divided by verified trials. It is unavailable when no trial verifies or any completed trial lacks provider-reported cost.

## Suite and candidate contracts

A suite has `schema_version = 2`, a name, repetition count, per-process timeout, total configured cost ceiling, and a bounded list of cases. Each case names a safe relative fixture template, goal, allowed paths, optional Cargo test filter, and a **required** held-out filter. There are no arbitrary shell acceptance commands.

A candidate has a name, model, maximum turns, optional model-token ceiling, per-trial cost ceiling, and optional prompt suffix. The runner rejects a plan whose worst-case configured per-trial ceilings exceed the suite's total ceiling.

Unknown TOML or JSON fields are rejected. Digests are stable but non-cryptographic; they are drift detection, not signatures.

## Held-out acceptance

Every case names two Cargo test filters: the one the agent is told about, and a held-out one it is never told about and never sees. The held-out test runs before the agent as well as after.

Without it, a verified patch proves only that the agent satisfied the test it was shown — which is the one thing a candidate that games the fixture can always do. The two filters must differ; a held-out test the agent was shown holds out nothing, and a held-out test that already passed on the pristine fixture certifies nothing, so both are rejected.

Version 1 reports carry no held-out evidence and are refused rather than compared.

## What counts as verified

Every condition is independently checked by the parent:

1. Acceptance was executed against the pristine fixture and failed, on the shown test and on the held-out one.
2. A fresh fixture-rooted worker subprocess returned canonical terminal status `completed`; structured `blocked` output is rejected.
3. Acceptance was executed again and passed, on both tests.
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
      held-out-initial.log
      held-out-final.log
      agent-stdout.json
      agent-stderr.log
```

The run record includes candidate/build identity, fixture digest and base commit, head commit, changed/off-scope paths, acceptance commands and exit codes for both tests, bounded log paths, model/token/cache/cost telemetry, retries, turns, duration, and failure reasons. Metrics that the provider or worker cannot substantiate remain unknown or zero with explicit reporting counts.

The host repository must not gain tracked or visible untracked changes. Ignored `target/` artifacts are allowed. No host patch is committed or landed.

## Safety and current limits

- Production commands use explicit argument vectors, never a shell. Unix subprocess groups are killed on exit or timeout; output is bounded.
- Trials run sequentially in the first release. Provider-backed runs are opt-in and can spend money; `just lab-smoke` is not part of the default verification gate.
- Existing host configuration may supply credentials through normal environment discovery. Credentials and raw environment files are never written to run records.
- Significance is tested; magnitude is not. A significant result says the direction is real, not that it is large enough to route on.
- Acceptance is currently Cargo-test-oriented. Model quality and actual provider availability are not simulated by the offline suite.
- A nonzero run or comparison exit status still leaves evidence for inspection. `lab-agent` is an internal bridge, not a stable end-user interface.

The offline suite uses fake workers and real fixture acceptance commands. Provider-backed execution is implemented but was not exercised by the automated tests.
