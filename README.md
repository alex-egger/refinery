# refinery

[![CI](https://github.com/alex-egger/refinery/actions/workflows/ci.yml/badge.svg)](https://github.com/alex-egger/refinery/actions/workflows/ci.yml)

refinery is a coding agent I built to run on my own machine. It is Rust, it starts in 5 ms, and
it holds its own output to checks a program can run rather than a model's say-so: a change
contract that stops at a branch waiting for my approval, a report's citations verified with no
model in the loop, and an eval layer that will not call a difference an improvement unless the
matched pairs say so.

Under that sits a Ratatui terminal UI over a streaming multi-turn agent, seventy-six native tools
whose file access stays inside the workspace, and git-worktree-native swarms whose work lands on
your branch only after passing a verified merge queue. An API key is optional. With none, the model
runs on your hardware and nothing the model sends leaves the machine.

168k lines of Rust across twenty crates and 1,501 tests. It starts in 5 ms, peaks at 13.2 MiB of
memory and ships as a 37.9 MB release binary (36.2 MiB). Every figure here was measured on one
laptop: the lines, the tests and the binary on 2026-12-14, the rest as recorded in
[docs/BENCHMARKS.md](docs/BENCHMARKS.md). The repository is in active development, so expect them
to have moved; they are measured again about once a week, and only then.

![refinery starting up, answering a question about its own source tree with tool calls, fanning a second prompt out to three research subagents, then asking before it runs a shell command](assets/refinery-demo.gif)

Thirty seconds recorded against a scripted stand-in model, so the take is reproducible: the startup,
a question answered with tool calls, a prompt fanned out to three research subagents and merged into
one table, and a `shell` call that waits for a `y` before it runs. [The same cut in full quality
(MP4).](assets/refinery-demo.mp4)

## Quick start

**Binaries ship with a tagged release.** A `v*` tag is what publishes them: the workflow builds every
target below, smoke-tests the ones its runner can execute, and publishes one release holding the
archives and a `SHA256SUMS` file. Check [the releases page](https://github.com/alex-egger/refinery/releases) —
if it is empty, no tag has been pushed yet and the way in is to build from source, below:

| System | File |
|---|---|
| Linux x86_64 | `refinery-<version>-linux-x86_64.tar.gz` |
| Linux arm64 | `refinery-<version>-linux-aarch64.tar.gz` |
| macOS Intel | `refinery-<version>-macos-x86_64.tar.gz` |
| macOS Apple silicon | `refinery-<version>-macos-aarch64.tar.gz` |
| Windows x86_64 | `refinery-<version>-windows-x86_64.zip` |

Each archive holds the binary, this README and the licence, and `SHA256SUMS` on the same page covers
every file: `sha256sum -c SHA256SUMS` checks them all at once. The Linux builds are static, so one
binary runs on any distribution.

When a release exists, two warnings come with it, and neither is a fault in the binary:

- **macOS** builds are not notarized, so a copy downloaded in a browser is refused the first time.
  Fetch it with `curl`, or clear the flag once: `xattr -d com.apple.quarantine refinery`.
- **Windows** shows a SmartScreen warning for the same reason: choose More info, then Run anyway.

The model that runs on your own hardware has no build for an Intel Mac, and the one that draws
pictures has none for an Intel Mac or for Linux on Arm, so on those machines bring an API key.

To build from source you need a Rust toolchain that supports edition 2024. The only C in
the build is `aws-lc` and the SQLite that sqlx brings, both built by the compiler a standard Rust
install already comes with, so there is nothing else to install on Linux, macOS, or Windows.

```bash
cargo run --release --locked     # opens the TUI: on a provider's model if it finds a key, else on the model on this machine
cargo test --workspace --locked  # offline; no credentials needed
```

To use a provider, give it a key: `refinery setup` saves one in your own config file, where only you
can read it (`--key-stdin` keeps it out of your shell history), or export one — `OPENAI_API_KEY`,
`ANTHROPIC_API_KEY`, or a provider's own (`GROQ_API_KEY`, `OPENROUTER_API_KEY`, …) — or put one in a
`.env.toml` or an env file (`env.toml`, `.env.local`, `.env`, …). It finds keys on its own, in the
order listed in [docs/CONFIGURATION.md](docs/CONFIGURATION.md), and `refinery doctor` says which one
it found and what is missing.

The model on this machine is small. It lists, reads, writes and patches files, runs a shell command
and draws an image. It loses the thread on anything that needs arithmetic or counting, the first
answer of a session waits a few seconds while the prompt is read, and a long session gets slower as
its prompt grows.

`refinery --help` lists the subcommands. The TUI is the default, and `swarm`, `wargame`, `build`,
`design`, `resume`, `kill-chain` and `build-chain` open it in one state. From a shell, without the
UI, there is `swarm --headless` (a JSON control facade for scripting), `swarm --run` (one convoy,
unattended), `wargame --list` (the games that have been played), `proofpatch`, `lab`, `bench`,
`memory` (the saved notes and the ledger), `doctor` (what this machine is set up to answer with,
and what is missing) and `setup` (save a key, or fetch the model on this machine).

## What is different here

Most of this category is a loop, a set of tools and a terminal. These are the parts that are not.

Three complaints show up again and again in tools of this kind: parallel agents breaking each
other's work at merge time, agents deleting files nobody asked them to, and MCP tool schemas
eating the context window. The merge queue below answers the first, the approval gate the
second, and per-role tool exposure the third.

**A merge queue that verifies, and bisects what fails.** Agents work in separate git worktrees. A
finished task branch is merged into a staging worktree, verified with `fmt`/`check`/`test`, bisected
to the branch that broke it, journaled, and fast-forwarded onto your branch only from a clean host.
Nothing reaches your branch because a model said it was done.

**ProofPatch** turns a versioned contract (a goal, allowed paths, a turn limit) into an isolated
task, then projects durable state into an evidence report saying what landed and what was
verified. Its default endpoint is a branch waiting for you, and worker prose is never treated as
verification. [docs/PROOFPATCH.md](docs/PROOFPATCH.md)

**Loop Lab** runs immutable fixtures in throwaway repositories, holds out a test the agent is
never shown, and compares against a named baseline in an append-only ledger that survives
`cargo clean`. Two runs of the same configuration are refused outright, because there is no delta
to attribute. A pass that comes back `inconclusive` means no harm was shown, not that anything
improved. [docs/LOOP_LAB.md](docs/LOOP_LAB.md)

**A citation check with no model in it.** `/sources check report.md` reads the citations and the
quotations: every `[S#]` has to be a stored source, every quotation has to be in a source cited
where it stands. The exit code says whether the report holds.

**A measurement that was wrong, published.** Local swarm concurrency buys about 1.8x on this
hardware, not 4x. The 4x was prompt-cache reuse across identical prompts. The same document says
why a core-count heuristic overshoots by three to six times.
[docs/LOCAL_SWARM_CONCURRENCY.md](docs/LOCAL_SWARM_CONCURRENCY.md)

The gaps are published too. [Known gaps](#known-gaps) lists what this does not do, including the
approval gate's blind spot under a subagent.

## Local first

- **No key, no problem.** refinery looks for an API key on its own: the environment, an env file
  (`.env`, `.env.local`, `env.toml`, …), the project's `.env.toml`, your config file — and a
  provider's own key under its own name, `GROQ_API_KEY` and the like. If there is none anywhere,
  it carries on. The first run asks which models to put on the machine — one of four chat models,
  the smallest ticked to begin with, and the one that reads pictures beside it — shows how far
  each download has got under the splash, and remembers the answer.
  [mistral.rs](https://github.com/EricLBuehler/mistral.rs) (36 MB) serves the chat model that
  answers: Liquid's LFM2.5-1.2B-Instruct (731 MB) unless you name Qwen3-1.7B (1.1 GB),
  Llama-3.2-3B-Instruct (2.0 GB, under Meta's community licence) or Qwen3-4B (2.5 GB) instead,
  every file checked against a pinned checksum. After the first
  time it is ready in about a second, and it stops with the session. `provider = "local"` in a
  config file, or `REFINERY_PROVIDER=local`, picks it even when a key is set. `/models` lists the
  models this machine can run, puts one on or takes one off, and names the one that answers;
  `refinery doctor --fetch` brings what is missing for a session here. Where the four are not
  enough, the first run can also search Hugging Face for a model that fits this machine, from the
  publishers refinery lists, mixture-of-experts models first — their pace is their active
  parameters, not all of them. A file picked there is pinned to its commit and its checksum when
  it is installed, and kept only when it is the file it said it was. `/models search <words>` does
  the same later, from a session, and `/models install <org>/<name>@<file>` takes a quantisation
  of its own.
- **Pictures on your own CPU.** Ask for a picture and `image_gen` draws it with SD-Turbo through
  [stable-diffusion.cpp](https://github.com/leejet/stable-diffusion.cpp): 512 px in about thirteen
  seconds, nothing to pay, nothing leaves the machine. The engine (25 MB) and the model (2.6 GB) are
  fetched once, each file checked against a SHA-256 pinned in the source, and an interrupted download
  resumes where it stopped. A second small model, LFM2.5-VL-450M (902 MB), lets the agent read a
  picture of the workspace with `image_read`, on the same machine and the same way; the first
  picture it is asked to read fetches it.
- **With no key, nothing the model sends leaves the machine.** The prompt and the files the model
  reads go to a server on `127.0.0.1`, and the picture goes to an engine in a process of its own.
  The model has eight tools, and the only one of them that could reach the network is `shell`,
  which asks every time. `@` will not put a credential file into a prompt, and the file tools
  cannot leave the workspace.
- **A key when you want one.** OpenAI, Anthropic, or any endpoint that speaks the OpenAI API. With
  one, `image_gen` can draw with the provider's image model instead (1024 px, about a cent an
  image). Whichever engine draws, the call asks first and says which one, and what it costs, before
  anything is fetched or billed.
- **Outside git too.** In a plain folder the file and shell tools work as usual; convoys, worktrees
  and the Refinery are switched off, and the tools behind them are not offered to the model.

## The terminal

- **A TUI that stays out of the way.** A plain scrolling transcript, one accent colour, and a live
  table while subagents run. A small factory stands on the rule at the top of the window: still
  while idle, puffing smoke and turning out crates while the agent works.
- **Tabs, by vim's names.** Sessions sit side by side, each named after the first prompt typed into
  it: `:tabnew`, `gt`, `gT`, `2gt`. The tab line says what is happening in the ones you are not
  looking at: `▶` while a turn runs or a call waits there for you, `+3` once three turns have finished
  there since you looked, `•` for an unsent draft.
- **`@` a file, `$ ` a command, `/paste` an image.** `@` in the composer brings a file into the
  prompt from a list of the workspace's paths. `$ ` runs a command of your own with nothing to
  approve, and the model reads what it printed. `/paste` sends the image in the clipboard with the
  next prompt.
- **Every tool asks first, in a session you are talking to.** A read, a write, a build, a subagent:
  the call waits above the input box until you answer. `y` allows it once, `a` allows that tool for
  the rest of the run, `n` or `Esc` refuses it, and the model is told that you did. `shell` asks
  every time, inside the tool, with the command on screen — under a subagent too — and runs in its
  own process group, killed on timeout. `/permissions` answers up front for one tool or a whole
  class: `/permissions allow reads` stops the asking for every read. An answer lasts for the run and
  is never written to disk. The rule stops at the session: inside a delegated worker, and in a run
  with no interactive session, every tool but `shell` goes through without asking.
- **MCP servers start off.** Nothing is spawned at launch. `/mcp on` connects the configured servers
  at the next turn boundary, and `/mcp off` stops them again.

## Specialists, skills and memory

- **Forty specialists, one call away.** `delegate_task` takes a role, and all forty of
  them are read-only analysts: `analyst`, `quant`, `osint`, `defense`, `cyber`, `drone`,
  `manufacturing`, `hardware`, `geopolitics`, `legal`, `cfo`, `collector`, `missile`,
  `industry`, `loitering`, `hunter`, `aerial`, `maritime`, `air_supremacy`, `land`,
  `surveillance`, `counterintel`, `logistics`, `infrastructure`, `defensive`, `radar`, `sonar`,
  `stealth`, `rust`, `python`, `small_arms`, `munitions`, `tactics`, `aerospace`, `kill_chain`,
  `build_chain`, `arsenal_os`, `incentives`, `first_principles` and `blue_team`. Each comes with
  its own method and its own tools. The cyber specialist reads a host's DNS, certificate and
  headers, and runs `nmap`, `nuclei` or `semgrep` when one is on the machine, on a host you
  named and with every command waiting for your `y`. The blue-team analyst reads the machine
  refinery is running on, layer by layer, for what should not be running, listening or starting
  on its own — changing nothing, reaching no network, and never calling the machine clean
  ([docs/HOST_AUDIT.md](docs/HOST_AUDIT.md)). The defense specialist opens a budget book and
  names the page; the hardware engineer opens a datasheet and a bill of materials; the CFO
  strategist ties a ledger out before naming a runway; the legal analyst reads a contract against
  itself and says at the top when it needs a lawyer. A specialist works from public sources,
  keeps what
  it fetched as sources it can cite, and puts a source next to every claim. The weapons-adjacent
  methods hold their own lines: nothing designs or improves a weapon, and the missile,
  loitering-munitions and munitions methods refuse anything past the depth of a published fact
  sheet.
- **Skills: a method, loaded when a task calls for it.** A skill is a folder with a `SKILL.md`: two
  lines of front matter, then the method. Forty-five come compiled in — a method a specialist,
  from data analysis to a production line's OEE, a contract's clauses, a company's runway and a
  radar's range equation, plus `budget-walk` for a justification book, `matrix-game` for
  arguing a move in a wargame, `white-cell` for ruling one, `cyber-tabletop` for arguing a move
  in a cyber tabletop and `red-team` for attacking a plan of yours — and a folder in
  `~/.config/refinery/skills/` or `.refinery/skills/` in a project adds your own. Twenty-one of
  the forty-five are defence and intelligence methods and four more are adjacent to them
  (collection, geopolitics, logistics, infrastructure); the other twenty are general — code review,
  data, legal, finance, hardware, OSINT, red-teaming and wargaming. The prompt carries only their
  names and a line each; `skill load` puts the whole method into the instructions, and a delegated
  task names the skills it starts with.
  [docs/SKILLS.md](docs/SKILLS.md)
- **Notes that come back.** `remember` keeps a decision, a how-to, a fact or a preference in one
  SQLite file in your data directory, and `recall` finds it by its words. In a later session the
  notes that match a tab's first prompt go in front of it, marked as possibly stale. `/memory`
  lists them and removes one; the model can save and change a note, and only you can remove one.
  Every query is checked against the real schema at compile time. [docs/MEMORY.md](docs/MEMORY.md)
- **Conversations that come back.** Each tab's conversation — the prompts, the model's answers and
  its calls — is kept in the same file as it goes, and `/resume` lists what this workspace saved
  and takes one up again where it left off; `refinery resume <id>` does the same from a shell. A
  picture is left out and a line stands where it was, the run's keys never reach the file, and
  `[memory] conversations = false` saves none. [docs/MEMORY.md](docs/MEMORY.md)
- **A ledger of what a run took.** Every model call and every tool call is counted per agent:
  tokens, cost, latency, how the call ended, and how many times you were asked. `/usage` shows this
  tab's; `refinery memory stats` shows the whole file's.

## Research and analysis

- **What a tool reads is kept, with a number.** `web_fetch` keeps a page as a dated source, and
  its answer opens with the citation — `[S12] A title · https://… · fetched 2026-12-05` — before
  the text. A copy fetched within the day is served again unless the call says `refresh: true`,
  so a second run reads the same text. `web_search` finds (a hit is not a source),
  `wayback_fetch` reads a page as the Wayback Machine captured it, `feed_read` reads a feed, and
  a PDF, a deck, a workbook or a text file of the workspace goes into a library a page, a slide
  or a sheet at a time. `source_search` and `source_open` get any of it back.
- **A report can be checked, and no model is in the check.** `/sources check report.md` reads
  the citations and the quotations: every `[S#]` has to be a stored source, every quotation has
  to be in a source cited where it stands, and the sources fetched today that the report cited
  nowhere are listed at the end. The shell command's exit code says whether the report holds.
- **The public record and the open internet, a lookup each.** `contract_lookup` (USAspending),
  `congress_search`, `govinfo_search`, `crs_search`, `edgar_filing`, `case_lookup`
  (CourtListener), `country_profile` (the World Bank), `datasheet_lookup`, `sam_lookup`
  (SAM.gov), `rdap_lookup`, `cert_history`, `host_profile`, `sanctions_check` (the OFAC and UN
  lists), `advisory_lookup` (NVD and CISA's known-exploited list), `attack_lookup` (ATT&CK),
  `ioc_extract` and `ioc_check`, `email_headers`, `flight_track` and `ship_track` (what ADS-B
  and AIS receivers heard around a place). A key is optional wherever one can help at all;
  `sam_lookup` and `case_lookup` need one, and `sam_lookup` keeps its own budget of eight calls
  a day because a personal key is worth about ten. Every answer says which source gave it and
  when. [docs/ANALYSIS.md](docs/ANALYSIS.md) has the table of what each allows.
- **Watch.** A feed, a page or a query read again on its own while the TUI is open, every
  fifteen minutes by default; what is new lands as a card in the transcript, and a `gdelt` watch
  keeps a volume line. Nothing runs while refinery is closed.
- **The ACH matrix.** A question, the hypotheses as columns, the evidence as rows — no row
  without the stored source it stands on — and a rating in every cell on Heuer's scale. `show`
  totals each hypothesis's inconsistencies, and names the row or column that would change the
  leader. The numbers never call a hypothesis true.
- **The dossier.** Entities and the relations between them, each tied to the stored public
  source that states it, never inferred. `/dossier <name>` draws the neighbourhood on screen;
  `/dossier export` writes a table and a Mermaid graph; an entity leaves only with the number of
  the source it was added from.
- **The referee in the terminal.** `/wargame <scenario>` starts a game in your tab: the moves
  draw as a table, and while one waits for a ruling the next line you send is the ruling and not
  a prompt — `<n> ok|part|fail - reason`, one a line — or `/game auto` hands the table to a
  white-cell leaf that rules as argued and stands down when it comes up short twice.
- **A red team of your own plan.** `/redteam <file | text>` runs four stances against it in
  parallel — the adversary, the assumptions, the effects, the steelman — and a synthesis ranks
  their critiques into `redteam/<slug>.md`, a claim a line with its source and what would answer
  it; the leaves argue and do not execute.
- **A decision weighed.** `/decide <question>` runs a draft leaf, then a challenge and a score
  at the same time, shows the weighted totals and writes `decisions/<slug>.md`; every score
  carries its reason, a pair nobody scored is never read as a zero, and the line the answer ends
  on is that a score is an argument written down, not a measurement.
- **A look at your own machine.** `host_audit` reads it in ten layers — what listens, what
  runs and from where, what starts by itself, what changed lately — changing nothing, never
  running `sudo`, reaching no network and printing no secret; it is the machine telling on
  itself, and no run of it calls a machine clean. [docs/HOST_AUDIT.md](docs/HOST_AUDIT.md)

## Under the hood

- **A real agent loop.** Streaming turns, typed tool arguments, bounded turns, and recovery from
  provider rate limits that resumes from the last completed tool result instead of redoing work.
- **Context treated as a budget.** Reads return `line#hash` anchors, patches are checked against
  them, stale tool output is tombstoned, and history is compacted.
- **Budgets that stop a run.** Caps on turns, tokens and dollars, for the session and for each
  subagent, with output caps and a process-group kill on `shell`.
- **Swarms.** A Convoy is a DAG of tasks; dependency-ready, path-disjoint waves run in separate git
  worktrees, and stale worker callbacks are rejected by attempt fences.
- **The Refinery.** Finished task branches are merged into a staging worktree, verified with
  `fmt`/`check`/`test`, bisected on failure, journaled, and fast-forwarded only from a clean host.
- **A workspace of twenty crates, each depending only on the ones below it, with no `unsafe`.**
  Every crate root carries `#![forbid(unsafe_code)]`, so the compiler refuses it, not a
  convention. The base holds what every crate needs: paths, keys, configuration, retries, the
  one error type, the model presets, the roles, the class of a tool. The memory crate holds the SQLite file, the
  notes, the ledger, the sources and the conversations, and the seven tools the model works them with. The tools
  crate holds sixty-one of the seventy-six native tools and the approval broker. The other
  fifteen are each in the crate that drives them: the two image tools, the skill tool, the
  swarm's own four and the decision tool, in the crates above. Over them stand the tool lists and
  the registry, the terminal, the agent and the lab, and the application at the root is the
  command line alone, which starts them; [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) has the
  map. Edition 2024, on tokio, 168k lines. The only C in the build is `aws-lc` and the copy of
  SQLite that comes with sqlx. 1,501 tests, and CI runs the gate on Linux, macOS and Windows.
  The nineteenth crate is `rsdk-v1`, a shorter way to run commands and to walk
  paths, which stands on none of the others and is used by none yet. The twentieth is `gui`, the
  native window beside the terminal, built with `just gui`: its renderer is an optional
  dependency that the gate and the terminal's binary never build, and
  [docs/BLITZ.md](docs/BLITZ.md) says what it is and what it holds.

The swarm role names (Mayor, Rig Lead, Convoy Lead, Polecat) follow Steve Yegge's
[Gas Town](https://github.com/gastownhall/gastown) model.

## Performance

Measured on one laptop: AMD Ryzen AI 9 HX 370, 12 cores / 24 threads, Linux, and the CPU alone for
every number here. [docs/BENCHMARKS.md](docs/BENCHMARKS.md) has the method and a recorded run.

- **5 ms to start, 14 MB of memory.** `refinery swarm --headless '{"action":"health"}'` starts, reads its state and exits
  in about five milliseconds (median of 30 warm runs), and peaks at 13.2 MiB. The release binary on
  Linux x86_64 is 40.1 MB (38.2 MiB), measured with `just release`; the static builds a tagged
  release publishes are not measured here.
- **The harness stays out of a tool call's way.** Mounting the tool registry took 184 µs in the recorded bench run,
  reading the largest file 0.29 ms, a grep at its cap of 200 matches 0.7 ms, pruning a 400-message
  history 0.55 ms, a search over a thousand saved notes 0.55 ms, and a search over a thousand
  stored pages 0.62 ms. `refinery bench` times these
  and eight more on your own tree, with no model and no key:

  ```bash
  cargo run --release --locked -- bench
  ```

- **A model with no key and no GPU.** LFM2.5-1.2B on the CPU writes at 44–59 tokens a second. The
  first answer of a session waits about four and a half seconds while a 2,900-token prompt is read,
  and in a conversation the engine's prefix cache spares most of that on later turns.
- **A picture with no key and no GPU.** SD-Turbo draws 512×512 in about 13 seconds.

## How it is checked

```bash
cargo fmt --all --check
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings -D clippy::unwrap_used -D clippy::expect_used
cargo test --workspace --locked
```

CI runs these on every push and every pull request. Together they are `just verify`. CI also runs
`cargo audit`; the one advisory it ignores, and why, is written down in [SECURITY.md](SECURITY.md).

## How it was built

I started refinery in mid-September, after iterating on prototypes since July, and kept the
repository private until it was usable. That is why the history is short: the first commit is the
code arriving, and everything after it is the work since I opened it up.

It was built with AI assistance, and I still write code in it by hand, less and less of it as the
models get better. Pure vibe coding costs problem-solving capacity and coding ability. [A randomized
trial of developers learning a new library](https://arxiv.org/abs/2601.20245) found that AI use
impaired their conceptual understanding, code reading and debugging, and that the ones who
delegated the whole task gained some speed and lost the learning. I would rather keep my
skills and judgement sharp.

The part I do is the part around the model: which tools exist, what each one is allowed to do, what
a program has to check instead of a model's word, and what happens when a run goes wrong. The design
decisions are in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and the measurements are in
[docs/BENCHMARKS.md](docs/BENCHMARKS.md); what still fails open is under Known gaps, below.

## What's next

In the works, none of it with a date:

- **Voice.** Push-to-talk in the terminal, with speech in and speech out through engines on the
  machine, and the transcript landing in the input box so the same approvals apply.
- **The gate under a swarm.** A subagent's own tool calls asking too, not only the launch that was
  approved when it was delegated.
- **Images that count and can be seen.** An image's price in the session's spend and under the
  dollar budget, and a picture drawn locally shown in a terminal that can show it.
- **The Refinery beyond Cargo.** A repository verified by its own test command, not only
  `cargo test`.
- **Swarms that outlive the terminal.** A daemon to keep a Convoy going with no TUI open.
- **More machines.** Engine builds for Intel Macs, and Linux on Arm for pictures, and a stronger
  model for the machines that can run one.

## Known gaps

This is an early project and these are real:

- **The gate covers the session you are talking to, and nothing under it.** Every tool a terminal
  session calls asks first. A subagent's own calls do not: they run under the launch you approved
  when it was delegated, inside its worktree and tool policy. A run with no one to ask, such as the
  headless swarm CLI, goes as it did before.
- **The workspace confinement is not an OS sandbox.** File tools resolve every path through the
  canonical workspace root and refuse to leave it, and a secret-path policy keeps credential files
  out of reach — but that is path canonicalization and policy checks, not landlock, seccomp or
  namespaces. `shell` is not confined at all: it runs a command with your own privileges, which is
  why it asks every time.
- **What refinery fetches for a model cannot reach this machine.** `web_fetch`, `feed_read`,
  `watch` and the pages behind `docs_search`, `wayback_fetch` and `datasheet_lookup` refuse a host
  that is, or resolves to, a loopback, private, link-local or reserved address, on the first hop
  and on every redirect; the cloud image download has the same rule. None of them uses a proxy, so
  a proxy cannot hide where they go, and none of them can read a server on your own machine. A tool
  that reads a configured source goes wherever the configuration points, private addresses
  included. MCP servers are off at launch now; the built-in set is pinned to exact versions. A
  configured server runs the command its entry names, wherever that goes, and one named by the
  repository's own `.env.toml` waits for you before it runs.
- A saved note is the model's word for it. Nothing checks a note before it goes in front of a later
  prompt beyond the warning that it may be stale, and the file holds the notes in plain text — and
  the conversations too, prompts and answers as they were said, with a key of the run taken out and
  nothing else. Anyone who can read that file can read what was said; `[memory]
  conversations = false` saves none from then on, and what was saved before stays until
  `/resume forget <id>` removes it.
- The USD budget cap sees only what the provider prices, so it still fails open — but no longer
  in silence: a call with no reported cost is kept in the ledger as unpriced and counted, the
  first one in a run on a hosted model is called out once, and every dollar total names the calls
  it leaves out. The cap cannot count what it is not told.
- A subagent's whole run has no timeout, only a deadline on each request to the model: a reply
  that sends nothing for ten minutes is given up (`reply_timeout`), and the run is asked once
  more and then fails. The stream watchdog pauses while a tool runs. The HTTP clients are
  bounded: the tools' two stop at thirty seconds, a download that sends nothing for a minute is
  tried again, and the cloud image call stops at three minutes.
- The Refinery verifies by running the workspace's own `cargo test`. It cannot verify a non-Cargo
  repository. A worker's commit is always checked against its task's `touch_paths`, and one that
  reaches past them escalates instead of moving on; a subagent that is not a Convoy task has no
  paths to be checked against.
- The image engine has builds for Linux on x86_64 (glibc 2.38 or newer), Apple silicon, and Windows
  on x86_64, with none for an Intel Mac or for Linux on Arm; the model engine has none for an Intel
  Mac. Only the Linux builds have been run here; the others come from the same pinned releases,
  unchecked. An image's price is on its result line and on the call's row in the ledger, though
  the session's dollar total and the cap still do not see it, and the cloud path was rehearsed
  against a stand-in rather than a paid API.
- **Some sites refuse scripts.** A page that answers a browser and not a script comes back as a
  sentence that says so, with the way around it that refinery has — save the page and add it to
  the library — and refinery does not work around a block.
- **Screening is not a clearance.** `sanctions_check` answers match, possible match or no match
  against the lists it names, and never "cleared"; a list it did not read is named as not read.
- **A game is not a forecast.** A wargame's sides argue from the givens a scenario states, and
  unless the scenario says otherwise they are one model arguing with itself; the referee is you,
  or with `/game auto` a leaf that rules the move as argued, and the check on all of it is you.
- **The host audit is the machine telling on itself.** A compromise at the kernel level can hide
  from every check a machine makes of itself, and no run of `host_audit` calls a machine clean;
  what it finds, you decide on.
- **A feed is what receivers heard.** `flight_track` and `ship_track` show what ADS-B and AIS
  receivers reported: an aircraft or a vessel out of range of every receiver, or transmitting
  nothing, is not in the picture, and each feed's terms travel with the answer.
- **Most failures are still known by their sentence.** Every error keeps what caused it and
  carries a kind to the model, but one written as a sentence is `other` unless an I/O error
  underneath says otherwise: a timeout of an HTTP client or a database is still known by its
  words, not its type.

## Documentation

- [The command line: the states the UI opens in, their flags, and every command](docs/CLI.md)
- [Architecture and module map](docs/ARCHITECTURE.md)
- [Native tool suite and the `LINE#HASH` protocol](docs/TOOLS.md)
- [Research and analysis: the sources, the citations, the lookups, watch, ACH, the dossier, the red team, a decision weighed](docs/ANALYSIS.md)
- [Wargames: the scenario, the loop, the log, the referee in the terminal](docs/WARGAMES.md)
- [The host audit: the machine read layer by layer](docs/HOST_AUDIT.md)
- [Swarms, ProofPatch, Loop Lab, and the headless JSON facade](docs/SWARM.md)
- [TUI: keybindings, commands, and request resilience](docs/TUI.md)
- [Configuration](docs/CONFIGURATION.md)
- [Skills: the built-in methods, and your own](docs/SKILLS.md)
- [Memory: saved notes, the ledger, the conversations, and `refinery memory`](docs/MEMORY.md)
- [Development and the verification gate](docs/DEVELOPMENT.md)
- [Benchmarks: what is timed, and a recorded run](docs/BENCHMARKS.md)
- [Security: how to report a vulnerability, and what is a documented limitation](SECURITY.md)

Deep dives: [Swarm Operator Runbook](docs/SWARM_RUNBOOK.md) ·
[One Swarm foundation](docs/ONE_SWARM_FOUNDATION.md) · [ProofPatch](docs/PROOFPATCH.md) ·
[Loop Lab](docs/LOOP_LAB.md) · [Blitz, the window beside the terminal: what was found](docs/BLITZ.md) ·
[Local swarm](docs/LOCAL_SWARM.md) · [Local swarm concurrency](docs/LOCAL_SWARM_CONCURRENCY.md)

## License

[MIT](LICENSE)
