# Development and the verification gate

A release candidate must pass all of the following from a clean checkout, followed by the gated
live smoke test in [docs/RSI_HANDOFF.md](RSI_HANDOFF.md):

```bash
cargo fmt --all --check
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings -D clippy::unwrap_used -D clippy::expect_used
cargo test --workspace --locked
cargo build --release --locked
```

With `just` installed, `just verify` runs the first four checks and `just release` additionally
builds the locked release binary. `--workspace` matters: cargo is run from the repository root,
where the root package is the application, and without the flag the check would cover the
application alone and silently skip `crates/base`, `crates/memory` and `crates/tools`.

The source fingerprint is deterministic drift detection, not a cryptographic integrity or
anti-tamper boundary. It covers every member's `src`, the member manifests, and the base crate's
build script. Production operation still requires the path, secret, scope, clean-host,
and human-review guards described below.

## Everyday commands

```bash
cargo fmt --all --check
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings -D clippy::unwrap_used -D clippy::expect_used
cargo test --workspace --locked
cargo build --release --locked
```

One crate alone builds and tests alone, which is the proof that it depends on nothing above it:
`cargo check -p refinery-tools`, or one of its tests by name, `cargo test -p refinery-tools <name>`.
It is also the quick loop: an edit is cheapest checked and tested in its own crate. After a
change to a tool, the two commands above take about half the time of the same commands over the
whole workspace, and they run the crate's tests alone.

## Benchmarks

`cargo run --release --locked -- bench` times the harness's own hot paths (tool mounting, grep,
`read_file`, outlines, diffs, line anchors, pruning, convoy validation, TUI rendering, token
estimation, a note recall, a source search, indicator extraction, an ACH matrix) against the
current workspace. `--json` and `--quick` narrow the output;
see [docs/BENCHMARKS.md](BENCHMARKS.md) for what each number means and a recorded run.

## Where a test runs

`cargo test -p <crate>` starts the crate's test binary in the crate's own folder, and for such a
binary the workspace root (`refinery_base::WORKSPACE_ROOT`) is still the repository's root. A
test never depends on the working directory and never changes it: a file it needs inside the
repository is made under `WORKSPACE_ROOT.join(…)`, and a child process that must run in the
repository is given `.current_dir(&*WORKSPACE_ROOT)`. The reason is that the working directory
is one value for the whole process, and the tests of a crate run side by side.

## The SQL query cache

The notes, the ledger and the sources ([docs/MEMORY.md](MEMORY.md)) are read through `sqlx`
macros, and every query is checked against the real schema when the crate is built. What the
macros check against is the cache under `.sqlx/`, at the repository's root. Every crate reads it
there, and no crate has a `.sqlx/` of its own: when a macro looks for a query's cached answer it
takes the first of these that exists — the folder `SQLX_OFFLINE_DIR` names, the crate's own
`.sqlx/`, then the workspace root's. CI sets no SQLx variable, so it relies on the third. The
cache is part of the source: a build with no `DATABASE_URL` (CI, a plain `cargo build`) reads it
and never opens a database.

To change a query, or to add a migration under `crates/memory/migrations/`, regenerate the
cache. The `sqlx` CLI is not needed: the macros write the cache themselves when they can reach a
database that has the migrations applied.

```bash
# A scratch database with every migration applied. Make it again after one is added.
mkdir -p target/sqlx-scratch && rm -f target/sqlx-scratch/memory.db
for migration in crates/memory/migrations/*.sql; do sqlite3 target/sqlx-scratch/memory.db < "$migration"; done

# Only the tracked cache stays, so a query that changed or went away leaves no file behind.
git clean -f .sqlx

# From the repo root. `touch` a file that holds a query first: cargo does not re-expand a macro
# for a change to the environment alone.
DATABASE_URL=sqlite://$PWD/target/sqlx-scratch/memory.db SQLX_OFFLINE_DIR=.sqlx cargo test -p refinery-memory --no-run

git status --short .sqlx    # a new query is a new file; a changed one, a changed file
```

`cargo test -p refinery-memory --no-run` and not `cargo check`, because a query that only a test
runs is expanded only when the tests are compiled. Compiling the memory crate's tests is enough:
every query of the workspace is in that crate, so `cargo test --lib --no-run` on the root
package alone no longer is.

A migration is one more numbered `.sql` file there; the tables are brought up to date by one
migrator, `MIGRATOR`, in the memory crate. A `#[sqlx::test]` with no argument finds the folder
`migrations` beside the manifest of the crate being compiled, which is right inside the memory
crate. In the tools crate such a test names the memory's migrator
(`#[sqlx::test(migrator = "refinery_memory::MIGRATOR")]`); in the application it names the
folder (`#[sqlx::test(migrations = "crates/memory/migrations")]`). A `#[sqlx::test]` gets a
database of its own under `target/sqlx/test-dbs/`, which `target/` already ignores. No test
opens the file in your data directory.

## Releasing

A release is a tag. Put the version in all four `Cargo.toml` files, then push the tag:

```bash
git tag v0.2.0
git push origin v0.2.0
```

[`.github/workflows/release.yml`](../.github/workflows/release.yml) builds the five targets — Linux
x86_64 and arm64 (static, against musl), macOS Intel and Apple silicon, Windows x86_64 —
smoke-tests the three their runners can execute, and publishes one GitHub Release holding the
archives and a `SHA256SUMS` file. It refuses a tag that disagrees with the version in
`Cargo.toml`, and four crates that disagree with each other. Run the workflow by hand from the
Actions tab to build the same artifacts and publish nothing: that is how a release is tried before
it is tagged. CI runs on a tag push as well, so the gate has been through the same commit.

Nothing is signed. A macOS binary is signed ad hoc, so it runs, but it is not notarized and a copy
downloaded in a browser is refused the first time; the release notes and the README say what to do
about it, and Windows shows a warning of the same kind.
