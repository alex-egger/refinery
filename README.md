# refinery

[![CI](https://github.com/alex-egger/refinery/actions/workflows/ci.yml/badge.svg)](https://github.com/alex-egger/refinery/actions/workflows/ci.yml)

A coding-agent harness written in Rust: a Ratatui terminal UI over a streaming multi-turn agent, a set of
workspace-sandboxed native tools, and git-worktree-native swarms whose work lands on the host branch only
after passing a verified merge queue.

![refinery starting up, answering a question about its own source tree with tool calls, then fanning a second prompt out to three research subagents](assets/refinery-demo.gif)

Thirty-four seconds of a real session on this repository, cut down from three minutes: the startup, a
question answered with tool calls, then a prompt fanned out to three research subagents and merged into
one table. [The same cut in full quality (MP4).](assets/refinery-demo.mp4)

## At a glance

- **One Rust crate**, edition 2024, on tokio. No `unsafe`. 637 unit tests plus integration tests.
- **A TUI that stays out of the way** — a plain scrolling transcript, one accent colour, and a live
  table while subagents run.
- **A real agent loop** — streaming turns, typed tool arguments, bounded turns, and recovery from
  provider rate limits that resumes from the last completed tool result instead of redoing work.
- **Context treated as a budget** — reads return `line#hash` anchors, patches are checked against
  them, stale tool output is tombstoned, and history is compacted.
- **Shell is fail-closed** — a `shell` call runs only with a one-shot approval, in its own process
  group, and is killed on timeout. No approval prompt is built yet, so for now it refuses every
  command.
- **Swarms** — a Convoy is a DAG of tasks; dependency-ready, path-disjoint waves run in separate
  git worktrees, and stale worker callbacks are rejected by attempt fences.
- **The Refinery** — finished task branches are merged into a staging worktree, verified with
  `fmt`/`check`/`test`, bisected on failure, journaled, and fast-forwarded only from a clean host.

The swarm role names (Mayor, Rig Lead, Convoy Lead, Polecat) follow Steve Yegge's
[Gas Town](https://github.com/gastownhall/gastown) model.

## Quick start

You need a Rust toolchain that supports edition 2024. The only C in the build is `ring`, which uses
the compiler a standard Rust install already brings, so there is nothing else to install on Linux,
macOS, or Windows.

```bash
cp .env.toml.example .env.toml   # add an OpenAI-compatible key; the file is gitignored
cargo run --release --locked     # opens the TUI
cargo test --locked              # offline; no credentials needed
```

`cargo run --release --locked -- --help` lists the subcommands: the TUI (default), `swarm` (a JSON
control facade for scripting), `proofpatch`, and `lab`. Configuration lives in
[docs/CONFIGURATION.md](docs/CONFIGURATION.md).

## How it is checked

```bash
cargo fmt --check
cargo check --all-targets --locked
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

CI runs these on every push. Together they are `just verify`.

## Known gaps

This is an early project and these are real. Roughly in the order they are being fixed:

- **The trust boundary is incomplete.** `shell` goes through the approval broker, but `cargo_check`,
  `cargo_test`, and `cargo_verify` run code the agent just wrote without it. And the broker has no
  prompt: nothing in the TUI can grant an approval, so `shell` refuses everything until that exists.
- `web_fetch` validates only the URL scheme, and the default MCP servers start eagerly at launch,
  including an unpinned `npx …@latest`.
- The USD budget cap is skipped when the provider reports no cost, so it fails open rather than closed.
- Subagent prompts and the HTTP client have no timeout, and the stream watchdog pauses while a tool runs.
- The Refinery verifies by running the workspace's own `cargo test`. It cannot verify a non-Cargo
  repository, and scope checks are off by default.
- Errors are mostly stringly typed.

## Documentation

- [Architecture and module map](docs/ARCHITECTURE.md)
- [Native tool suite and the `LINE#HASH` protocol](docs/TOOLS.md)
- [Swarms, ProofPatch, Loop Lab, and the headless JSON facade](docs/SWARM.md)
- [TUI: keybindings, commands, and request resilience](docs/TUI.md)
- [Configuration](docs/CONFIGURATION.md)
- [Development and the verification gate](docs/DEVELOPMENT.md)

Deep dives: [Swarm Operator Runbook](docs/SWARM_RUNBOOK.md) ·
[One Swarm foundation](docs/ONE_SWARM_FOUNDATION.md) · [ProofPatch](docs/PROOFPATCH.md) ·
[Loop Lab](docs/LOOP_LAB.md) · [RSI handoff](docs/RSI_HANDOFF.md)

## License

[MIT](LICENSE)
