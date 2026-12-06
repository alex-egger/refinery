# Development and the verification gate

A release candidate must pass all of the following from a clean checkout, followed by the gated
live smoke test in [docs/RSI_HANDOFF.md](RSI_HANDOFF.md):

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

## Everyday commands

```bash
cargo fmt --check
cargo check --all-targets --locked
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked
```

## Benchmarks

`cargo run --release --locked -- bench` times the harness's own hot paths (tool mounting, grep,
`read_file`, outlines, diffs, line anchors, pruning, convoy validation, TUI rendering, token
estimation, a note recall, a source search, indicator extraction, an ACH matrix) against the
current workspace. `--json` and `--quick` narrow the output;
see [docs/BENCHMARKS.md](BENCHMARKS.md) for what each number means and a recorded run.

## The SQL query cache

The notes, the ledger and the sources ([docs/MEMORY.md](MEMORY.md)) are read through `sqlx`
macros, and every query is checked against the real schema when the crate is built. What the macros check against is
the cache under `.sqlx/`. It is part of the source: a build with no `DATABASE_URL` (CI, a plain
`cargo build`) reads it and never opens a database.

To change a query, or to add a migration under `migrations/`, regenerate the cache. The `sqlx`
CLI is not needed: the macros write the cache themselves when they can reach a database that has
the migrations applied.

```bash
# A scratch database with every migration applied. Make it again after one is added.
mkdir -p target/sqlx-scratch && rm -f target/sqlx-scratch/memory.db
for migration in migrations/*.sql; do sqlite3 target/sqlx-scratch/memory.db < "$migration"; done

# Only the tracked cache stays, so a query that changed or went away leaves no file behind.
git clean -f .sqlx

# From the repo root. `touch` a file that holds a query first: cargo does not re-expand a macro
# for a change to the environment alone.
DATABASE_URL=sqlite://$PWD/target/sqlx-scratch/memory.db SQLX_OFFLINE_DIR=.sqlx cargo test --lib --no-run

git status --short .sqlx    # a new query is a new file; a changed one, a changed file
```

`cargo test --lib --no-run` and not `cargo check`, because a query that only a test runs is
expanded only when the tests are compiled. A `#[sqlx::test]` gets a database of its own under
`target/sqlx/test-dbs/`, which `target/` already ignores. No test opens the file in your data
directory.
