# refinery

[![CI](https://github.com/alex-egger/refinery/actions/workflows/ci.yml/badge.svg)](https://github.com/alex-egger/refinery/actions/workflows/ci.yml)

A coding-agent harness written in Rust: a Ratatui terminal UI over a streaming multi-turn agent, a set of
workspace-sandboxed native tools, and git-worktree-native swarms whose work lands on the host branch only
after passing a verified merge queue.

![refinery starting up, answering a question about its own source tree with tool calls, fanning a second prompt out to three research subagents, then asking before it runs a shell command](assets/refinery-demo.gif)

Thirty seconds recorded against a scripted stand-in model, so the take is reproducible: the startup,
a question answered with tool calls, a prompt fanned out to three research subagents and merged into
one table, and a `shell` call that waits for a `y` before it runs. [The same cut in full quality
(MP4).](assets/refinery-demo.mp4)

## At a glance

- **One Rust crate**, edition 2024, on tokio. No `unsafe`. 744 unit tests plus integration tests.
- **A TUI that stays out of the way** — a plain scrolling transcript, one accent colour, and a live
  table while subagents run.
- **A real agent loop** — streaming turns, typed tool arguments, bounded turns, and recovery from
  provider rate limits that resumes from the last completed tool result instead of redoing work.
- **Context treated as a budget** — reads return `line#hash` anchors, patches are checked against
  them, stale tool output is tombstoned, and history is compacted.
- **Every tool asks first** — a read, a write, a build, a subagent: the call waits above the input
  box until you answer it. `y` allows it once, `a` allows that tool for the rest of the run, `n` or
  `Esc` refuses it, and the model is told that you did. A `shell` command asks every time, runs in
  its own process group, and is killed on timeout. Subagents and headless runs never get the tool.
- **`@` a file, `$ ` a command, `/paste` an image** — `@` in the composer brings a file into
  the prompt from a list of the workspace's paths; `$ ` runs a command of your own with nothing
  to approve, and the model reads what it printed; `/paste` sends the image in the clipboard
  with the next prompt.
- **A local model with no key** — no API key anywhere means Liquid's LFM2.5-1.2B-Instruct through a
  mistral.rs server that refinery starts and stops itself, on chat completions, with seven tools.
- **An image, drawn either way** — `image_gen` writes a PNG into the workspace with SD-Turbo on
  your own CPU (about fifteen seconds at 512 px, nothing to pay, nothing leaves the machine) or
  with the provider's image model over the Images API (`gpt-image-1` at low quality, about a cent
  an image). The approval prompt says which one draws and what it costs before anything runs.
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
export OPENAI_API_KEY=...        # or ANTHROPIC_API_KEY; see docs/CONFIGURATION.md
cargo run --release --locked     # opens the TUI
cargo test --locked              # offline; no credentials needed
```

**No key? It still runs.** With no API key anywhere, refinery falls back to a model on your own
machine: Liquid's LFM2.5-1.2B-Instruct (0.8 GB), served by [mistral.rs](https://github.com/EricLBuehler/mistral.rs),
which refinery downloads on first use, starts, and stops with the session. The first start fetches
the engine and the model; after that it is ready in about a second. Nothing leaves the machine.
It is a small model: it lists, reads, writes and patches files and draws an image through seven
tools, and a prompt takes a few seconds. With no key at all, asking for a picture pulls SD-Turbo
(2.6 GB, once) and draws it on the CPU. `provider = "local"` in a config file, or
`REFINERY_PROVIDER=local`, picks it even when a key is set.

It also runs outside a git repository. There, convoys, worktrees and the Refinery are switched off
and the tools that need them are not offered; the file and shell tools work as usual.

Nothing runs on the model's word. Each call waits above the input box with what it is about, a
file it wants to read or write, a command, a URL, and nothing else is typed until you answer:
`y` once, `a` for the rest of the run, `n` or `Esc` to refuse. `/permissions` answers up front for
one tool or a whole class, so `/permissions allow reads` stops the asking for every read. An
answer lasts for the run and is never written to disk.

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

- **The gate covers the session you are talking to, and nothing under it.** Every tool a terminal
  session calls asks first. A subagent's own calls do not: they run under the launch you approved
  when it was delegated, inside its worktree and tool policy. A run with no one to ask, such as the
  headless swarm CLI, goes as it did before.
- `web_fetch` validates only the URL scheme. MCP servers are off at launch now, but the built-in set
  still includes an unpinned `npx …@latest` if you turn it on.
- The USD budget cap is skipped when the provider reports no cost, so it fails open rather than closed.
- Subagent prompts and the HTTP client have no timeout, and the stream watchdog pauses while a tool runs.
- The Refinery verifies by running the workspace's own `cargo test`. It cannot verify a non-Cargo
  repository, and scope checks are off by default.
- The model on this machine is small. It handles listing, reading, creating and patching files, and
  loses the thread on questions that need arithmetic or counting. The engine re-reads the whole
  prompt on every turn on a CPU, so long sessions get slower, and there is no engine build for Intel
  Macs.
- The image engine has builds for Linux on x86_64 (glibc 2.38 or newer), Apple silicon, and
  Windows on x86_64. Only the Linux build has been run; the other two come from the same pinned
  release, unchecked here. An image's price is on its result line but not in the session's spend,
  and the cloud path was rehearsed against a stand-in rather than a paid API.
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
