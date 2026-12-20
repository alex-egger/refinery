# refinery

[![CI](https://github.com/alex-egger/refinery/actions/workflows/ci.yml/badge.svg)](https://github.com/alex-egger/refinery/actions/workflows/ci.yml)

*(a coding agent, written in Rust. You will be hearing about the Rust again)*

Another coding agent. I know how the sentence lands; the census form for them arrives with the
checkbox pre-printed. Mostly this category is a loop, some tools and a terminal. What refinery adds
is one refusal, held everywhere: the model's word for its own work is not evidence. Change
contracts stop at a branch waiting for your approval. Report citations are verified with no model
in the loop. The eval layer will not call a difference an improvement unless matched pairs say so.
An API key is optional; with none, the model runs on your hardware and nothing it sends leaves
the machine.

![refinery starting up, answering a question about its own source tree with tool calls, fanning a second prompt out to three research subagents, then asking before it runs a shell command](assets/refinery-demo.gif)

Thirty seconds against a scripted stand-in model: startup, a question answered with tool calls,
a prompt fanned out to three research subagents and merged into one table, and a `shell` call
that waits for a `y` before it runs. [Full quality (MP4).](assets/refinery-demo.mp4) A moving
picture says more than a page of prose, so the demo sits at the top and the page stays short.

## Receipts

Measured on one laptop and re-measured about once a week, and only then. If a number here has
drifted, the calendar did it.

| What | Number |
|---|---|
| Cold start | about 5 ms |
| Peak memory | 13.2 MiB |
| Lines of Rust | 168k across twenty crates |
| Tests | 1,501, run offline with no credentials needed |
| Release binary, Linux x86_64 | 37.9 MB (36.2 MiB) |

The lines, the tests and the binary were measured 2026-12-14. Every crate root carries
`#![forbid(unsafe_code)]`, so saying "no unsafe anywhere" is one compiler error away from
being a lie.

## Why care when you already have Claude Code

You have an agent. Statistically, several. These are the complaints refinery was built to answer:

- **Parallel agents breaking each other at merge time.** Workers live in separate git worktrees.
  Finished branches pass a verified merge queue: `fmt`/`check`/`test` in a staging worktree,
  bisected to the branch that broke it, journaled, fast-forwarded from a clean host. Nothing
  reaches your branch because a model said it was done, and models say all sorts of things.
- **Agents deleting files nobody asked them to.** Every read, write, build and subagent waits for
  your `y` (`a` for the rest of the run); `shell` asks every time, command on screen, under
  subagents too.
- **"I checked it, trust me."** Programs check instead. ProofPatch projects durable state into
  an evidence report saying what landed and what was verified. Loop Lab keeps a held-out test
  the agent never sees, refuses two runs of the same configuration because there is no delta to
  attribute, and reads `inconclusive` as no harm shown, not an improvement. `/sources check`
  audits a report's citations with no model in the loop.
- **MCP schemas eating the context window.** Tools are exposed per role, and the prompt carries
  names and one line each, no more.
- **Benchmark marketing.** The local swarm concurrency number was once published as 4x; the
  honest number is about 1.8x, and the correction sits beside it. The
  [known gaps](#known-gaps-the-sincere-part) are published too, all of them.

## Quick start

Binaries ship with a tagged `v*` release: check [the releases
page](https://github.com/alex-egger/refinery/releases). An empty page means no tag has been pushed
yet, and the way in is building from source.

| System | File |
|---|---|
| Linux x86_64 / arm64 | `refinery-<version>-linux-{x86_64,aarch64}.tar.gz` (static) |
| macOS Intel / Apple silicon | `refinery-<version>-macos-{x86_64,aarch64}.tar.gz` |
| Windows x86_64 | `refinery-<version>-windows-x86_64.zip` |

Each archive holds the binary, the licence and this README, with `SHA256SUMS` beside it. Two
host warnings, neither a fault in the binary: macOS builds are not notarized (fetch with `curl`,
or `xattr -d com.apple.quarantine refinery`), and Windows will show SmartScreen (More info,
then Run anyway). The local model has no build for an Intel Mac, and the one that draws pictures
has none for an Intel Mac or Linux on Arm, so bring an API key on those machines.

From source, a Rust toolchain that supports edition 2024 is the whole prerequisite. The only C in
the build is `aws-lc` and the SQLite sqlx brings, both built by the compiler a standard install
already comes with.

```bash
cargo run --release --locked     # opens the TUI: a provider's model if it finds a key, else the local one
cargo test --workspace --locked  # offline; no credentials needed
```

A key is optional. Export `OPENAI_API_KEY` or `ANTHROPIC_API_KEY` or a provider's own
(`GROQ_API_KEY`, `OPENROUTER_API_KEY`, …), drop one in an env file (`env.toml`, `.env.local`,
`.env`, …) or the project's `.env.toml`, or let `refinery setup` save one in your config file where
only you can read it (`--key-stdin` keeps it out of your shell history). With no key, the first
run offers to fetch a small local model, honest about its weaknesses, and nothing it sends leaves
the machine. `refinery doctor` reports what this machine is set up to answer with and what is
missing.

## Known gaps (the sincere part)

The jokes stop here. Four headlines; the full list, with details, in
[docs/KNOWN_GAPS.md](docs/KNOWN_GAPS.md):

- The approval gate covers the session you are talking to, not subagents beneath it.
- Workspace confinement is path canonicalization and policy checks, not an OS sandbox; `shell`
  runs with your privileges, which is why it asks.
- The USD budget cap fails open where providers do not report prices; the ledger names what it
  left out.
- The Refinery verifies with `cargo test`; it cannot verify a non-Cargo repository.

## The rest

`refinery --help` lists every subcommand, and `refinery doctor` says what this machine is
set up to answer with. Security reports go to [SECURITY.md](SECURITY.md). The deep reference (the specialists, swarm operations, wargames, the TUI keymap, memory and
skills, the architecture map) is kept outside this repository.

## License

[MIT](LICENSE)
