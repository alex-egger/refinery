# Configuration

refinery finds an API key on its own, and with none at all it uses a model on your machine. The
first place that has a key wins:

| # | Where | What it reads |
|---|-------|---------------|
| 1 | The environment, then a `.env` file | `REFINERY_API_KEY`, with `REFINERY_BASE_URL` and `REFINERY_MODEL` |
| 2 | `.env.toml` in the current directory or its parents | `personal` and `or_url` |
| 3 | A `.env` file in the project | `OPENAI_API_KEY`, then `ANTHROPIC_API_KEY` |
| 4 | Your config file | `personal` and `or_url` |
| 5 | The environment | `OPENAI_API_KEY`, then `ANTHROPIC_API_KEY` |
| 6 | None of those | `provider = "local"`: the model on this machine, described below |

So the shortest path in is:

```bash
export OPENAI_API_KEY=...      # or ANTHROPIC_API_KEY
cargo run --release --locked
```

The exported keys come last on purpose: they sit in a shell for every tool to share, and should not
quietly replace a provider this one was pointed at.

`refinery setup` writes a key into your config file for you: `refinery setup --key-stdin` reads it
from standard input, so it stays out of your shell history and out of `ps`, and the file is made
readable by you alone. `refinery doctor` prints what this machine is set up to answer with — the
provider and where its key came from, every place it looked, the models and the engine here, and
what to do next — and exits non-zero when nothing could answer. It calls no provider, so a key that
is here and wrong looks the same as one that works. Inside a session, `/setup` shows the same
picture and opens a masked prompt for a key; a key saved that way answers from the next start.

A variable already exported wins over the same one in a `.env` file. The address travels with the
key: `OPENAI_BASE_URL` is only read from the place the key came from, so a key is never sent to an
address that some other file chose.

"The project" is the current directory and its parents, up to seven levels and never above your home
directory. "Your config file" is `config.toml` in `~/.config/refinery/` (Linux, or
`$XDG_CONFIG_HOME/refinery`), `~/Library/Application Support/refinery/` (macOS) or
`%APPDATA%\refinery\` (Windows). An older `~/.env.toml` is still found too.

## Environment variables

| Variable | Read beside it | Defaults |
|---|---|---|
| `OPENAI_API_KEY` | `OPENAI_BASE_URL`, `OPENAI_MODEL` | api.openai.com, `gpt-5.4-mini` |
| `ANTHROPIC_API_KEY` | `ANTHROPIC_BASE_URL`, `ANTHROPIC_MODEL` | api.anthropic.com, `claude-haiku-4-5` |
| `REFINERY_API_KEY` | `REFINERY_BASE_URL`, `REFINERY_MODEL` | OpenAI, or Anthropic for a key starting `sk-ant-` |
| `REFINERY_PROVIDER` | `REFINERY_LOCAL_PORT` | `local` picks the model on this machine over any key; the port is 18421 |
| `REFINERY_IMAGE_MODEL` | | The image model `image_gen` draws with in the cloud, for one shell; otherwise a config file's `image_model` decides |

## Config file

Settings that are not the key (`[budget]`, `[swarm]`, `[mcp]`, …) layer: your config file first,
then the project's `.env.toml` on top of it. Keys are matched case-insensitively, and
`api_key`/`base_url` work in place of `personal`/`or_url`.

```toml
personal = "sk-..."                       # with no address: OpenAI's, or Anthropic's when it starts with sk-ant-
or_url = "https://openrouter.ai/api/v1"   # any endpoint that speaks the OpenAI API
# provider = "anthropic"                  # or "openai", or "compatible" (the default when or_url is set)
# provider = "local"                      # the model on this machine, key or no key
# route = "chat"                          # which endpoint an OpenAI-shaped server is talked to on; see below
# image_model = "gpt-image-1"             # the image model image_gen draws with in the cloud; see below

# Optional session defaults
model = "kimi"        # "kimi", "glm", "cheap", or any "provider/model-id"
verbosity = "verbose"  # "verbose", "full", or "compact"
```

Every setting is listed with its default in [.env.toml.example](../.env.toml.example). Template
files (`*.example`, `*.sample`, `*.template`) are never loaded as live configuration, and the
workspace sandbox blocks tool access to real credential files. See
[docs/SWARM_RUNBOOK.md](SWARM_RUNBOOK.md) for operator procedures and
[docs/RSI_HANDOFF.md](RSI_HANDOFF.md) for the extension workflow.

## The model on this machine

With no key found anywhere, or with `provider = "local"` in a file, or `REFINERY_PROVIDER=local`,
the agent talks to a small chat model served by [mistral.rs](https://github.com/EricLBuehler/mistral.rs)
on `127.0.0.1:18421`. refinery looks for the engine in `~/.cache/refinery/engine/<platform>/mistralrs`,
downloads it once from its release (36 MB, checked against the checksum GitHub reports for it), and
starts it. The model is one GGUF file in `~/.cache/refinery/models/<id>/` — LFM2.5-1.2B-Instruct
(731 MB) unless another was named — pinned to its length and its SHA-256, and the engine serves it
from there without asking anything of the network. The engine's log is `~/.cache/refinery/logs/mistralrs.log`. A server already
listening on the port is used as it is and left running when the session ends; one that a session
started is stopped with it.

The first run with no chat model on the machine asks which to fetch. One chat model is ticked — the
smallest — and the vision model beside it, 1.6 GB together, and the drawing model waits to be
ticked. The answer is kept in `models.toml` under the data directory, so it is asked once; a model
that was chosen and goes missing is fetched again without asking. `/models` puts one on or takes
one off at any time, and `/models use <id>` names the chat model that answers; the switch takes
effect at the next start. `refinery doctor --fetch` brings the engine and the model that answers
without opening the UI. There are six:

| Model | Size | What it is for |
|---|---|---|
| `lfm2.5-1.2b-instruct` | 731 MB | A chat model: what answers with no key, unless another is named |
| `qwen3-1.7b` | 1.1 GB | A chat model: a larger one that answers with no key |
| `llama-3.2-3b-instruct` | 2.0 GB | A chat model: a larger one that answers with no key, under Meta's community licence |
| `qwen3-4b` | 2.5 GB | A chat model: the largest one that answers with no key |
| `lfm2.5-vl-450m` | 902 MB | Reads a picture of the workspace for the chat model, through `image_read`, on the port above; fetched on the first picture read |
| `sd-turbo` | 2.6 GB | What `image_gen` draws with |

Each file is fetched from one commit of its repository and kept only when it is the length and
the checksum that commit reports. Llama 3.2 3B Instruct is under the Llama 3.2 Community Licence,
which is not an open-source licence: it carries Meta's acceptable-use policy and asks that the
model be attributed — <https://www.llama.com/llama3_2/license/>. A chat model that an earlier version had the engine fetch into
`~/.cache/refinery/hf` is linked into place rather than fetched again. `REFINERY_LOCAL_PORT` moves
the chat server; the vision model is served on the port above it.

It is a small model, and the session is set up for one unless the config says otherwise:

| Setting | Default with any model | Default with the local model |
|---|---|---|
| `max_turns` | 300 | 8 |
| `compaction` | `balanced` | `ultra`, so the history is pruned early |
| Sampling | the provider's | temperature 0 |
| Tools | by model ceiling | eight: `read_directory`, `read_file`, `grep`, `write_file`, `patch_lines`, `shell`, `image_gen`, `image_read` — the vision model `image_read` needs is fetched on its first call |

A `max_turns` or a compaction setting in a file is respected as written. To try the model with a
key in place: `REFINERY_PROVIDER=local cargo run --release --locked`.

## A server of your own

Any server that speaks the OpenAI API can answer in a provider's place: vLLM, `llama-server`, an
Ollama endpoint, a gateway on your own machine. Point the configuration at it:

```toml
personal = "local"                       # a key is required in the file; a bare server ignores it
or_url = "http://127.0.0.1:8000/v1"      # the server's /v1
model = "Qwen/Qwen3-30B-A3B"             # an id as /v1/models lists it
# route = "chat"                         # chat completions; the default for an address on this machine
```

`provider` is `compatible` on its own once `or_url` is set. A server on this machine is talked to
on `/chat/completions`, the one endpoint every OpenAI-shaped server serves; a hosted gateway keeps
the endpoint its API leads with, and `route = "chat"` or `"responses"` says which either way.

What a server of your own changes:

- **Many models.** `model` goes out as the server names it, so a scenario's per-side `model` picks
  one side's model off the same server.
- **Batching is the server's.** A turn's sides are sent at once — one request a side, all in
  flight together — and the server merges them into shared forward passes.
  `LOOP_MAX_CONCURRENT_SUBAGENTS` (32 by default) is the ceiling on runs in flight at once.
- **Prefix caching is the server's too.** vLLM caches the head concurrent prompts share and
  `llama-server` keeps a prompt cache per slot. A side's instructions and prompt are ordered so
  the text every side shares comes first and what differs — the private brief, the side's own
  notes — comes last.
- **A game is bounded in tokens.** A local server reports no cost, so `[wargame] max_cost_usd`
  cannot stop a game played on one; `[wargame] max_tokens` does, and the line the game closes with
  says what its runs read and wrote and how many of those tokens the server's cache served.
- **Tools need a parser.** A server that offers tool calls needs its tool parser on (vLLM's
  `--enable-auto-tool-choice` with `--tool-call-parser`), or a side cannot file its move.

Starting a server, playing a game on it and proving the path with one test is
[docs/LOCAL_SWARM.md](LOCAL_SWARM.md).

## Notes and the ledger

refinery keeps the notes the model saves, and a count of what each run took, in one SQLite file
under your data directory: `~/.local/share/refinery/memory.db` on Linux (or
`$XDG_DATA_HOME/refinery`), `~/Library/Application Support/refinery` on macOS,
`%LOCALAPPDATA%\refinery` on Windows. It is opened on a tab's first prompt, and nothing is sent
anywhere with it. One setting covers it:

```toml
[memory]
enabled = true
```

`enabled = false` keeps the file closed: no note is saved, and the run is not recorded.
[docs/MEMORY.md](MEMORY.md) says what is in the file, and how to read it from a shell.

## Keys for the lookups

The lookups work without a key, except the two that cannot; a key adds a source or lifts a
limit. They are set in `[keys]` in a config file, or in their own environment variable:

```toml
[keys]
brave = "REPLACE_WITH_REAL_API_KEY"    # web_search on Brave Search; `auto` prefers it when set
tavily = "REPLACE_WITH_REAL_API_KEY"   # web_search on Tavily; the other one `auto` prefers
api_data_gov = "REPLACE_WITH_REAL_API_KEY"   # congress_search and govinfo_search off the shared demo key
virustotal = "REPLACE_WITH_REAL_API_KEY"     # ioc_check on a domain or a file hash
sam_gov = "REPLACE_WITH_REAL_API_KEY"        # sam_lookup, which cannot answer without one
courtlistener = "REPLACE_WITH_REAL_API_KEY"  # case_lookup, which cannot answer without one
edgar_contact = "Your Name you@example.com"  # not a key: who the SEC may contact about this
                                             # program's requests, which its fair access rule
                                             # asks every automated client to declare
```

| Name | Variable | What it changes |
|---|---|---|
| `brave` | `BRAVE_API_KEY` | `web_search` answers from Brave, and `auto` asks it first |
| `tavily` | `TAVILY_API_KEY` | `web_search` answers from Tavily, and `auto` asks it first |
| `api_data_gov` | `API_DATA_GOV_KEY` | `congress_search` and `govinfo_search` off the shared demo key's limits |
| `virustotal` | `VIRUSTOTAL_API_KEY` | `ioc_check` adds VirusTotal's engines for a domain or a file hash |
| `sam_gov` | `SAM_GOV_API_KEY` | `sam_lookup` answers at all; a personal key allows about ten calls a day, and refinery keeps its own budget of eight with the answers cached for a day |
| `courtlistener` | `COURTLISTENER_API_KEY` | `case_lookup` answers at all |
| `edgar_contact` | `EDGAR_CONTACT` | the contact `edgar_filing` declares to the SEC; not a credential |

What each source allows without a key, and its limits either way, is the table at the end of
[docs/TOOLS.md](TOOLS.md). The `Debug` view of the configuration names the keys that are set and
never prints one, and what a tool says back names a key by its name and has the value taken out.

## Watches and wargames

```toml
[watch]
interval_minutes = 15   # how often the loop runs the watches that are due, while the TUI is open; 0 turns the tick off

[wargame]
max_cost_usd = 1.0      # what a game runs to by default; it stops at the cap and says so. A scenario may name its own
# max_tokens = 250000   # what a game's leaves may read and write between them; the cap that stops a game on a model that prices nothing
```

There is no daemon behind `[watch]`: the watches run while the TUI is open, on the tick, and
nothing runs while refinery is closed. [docs/ANALYSIS.md](ANALYSIS.md) covers the watches.

The TUI reads `[wargame] max_cost_usd` and `[wargame] max_tokens` once, when the session
starts, and holds them as the default caps of a game: `/wargame <scenario>` in a tab runs its sides
until the turns are out or they reach one of them, and a scenario that names a cap of its own
overrules it. The card the command commits shows the caps that will be spent against, because
starting the game is the approval to spend them. A game that reaches a cap stops there and says
so, in the transcript and in the log's own line; the line it closes with carries the dollars, the
tokens, and how many of those tokens the provider's prompt cache served. [docs/WARGAMES.md](WARGAMES.md) is the page for the game; a watch a
decision point or a finished wargame makes runs on the same tick as your own.

## Drawing an image

`image_gen` writes a PNG into the workspace, and can go one of two ways:

- **Local.** SD-Turbo through [stable-diffusion.cpp](https://github.com/leejet/stable-diffusion.cpp),
  on the CPU: 512 px, one step, about fifteen seconds on a recent laptop, nothing to pay and
  nothing leaves the machine. The first image fetches the engine (25 MB) and the model (2.6 GB in
  three files) into `~/.cache/refinery/image/`, each checked against the checksum its release
  reports, and says so on screen while it does. An interrupted download resumes where it stopped,
  and `/models install sd-turbo` fetches the model ahead of the first image.
- **Cloud.** The provider's image model over the OpenAI Images API, `{base_url}/images/generations`:
  1024 px, sharper, and billed by the provider. With an OpenAI key the model is `gpt-image-1` at
  low quality, $0.011 for a square and $0.016 for the longer shapes by its price list; what an
  image actually used is on its result line.

Which one draws: `engine = "local"` or `"cloud"` in the call, and otherwise the cloud when the
provider has an image model, the machine when it does not. The prompt that asks for your `y` names
the engine, the size and the price. `image_model` in a config file, or `REFINERY_IMAGE_MODEL` in
the environment, names the cloud model: an OpenAI key needs nothing, another endpoint
(`provider = "compatible"`) draws in the cloud only once a model is named for it, and Anthropic's
API and the model on this machine never do.

The engine's release is not the newest. Since October 2026 its Linux build is made on Ubuntu 26.04
and needs glibc 2.43 to start; the one pinned here asks for 2.38, which every distribution of the
last few years has. There is no build for an Intel Mac or for Linux on Arm. SD-Turbo is Stability
AI's, under a licence of its own: free for most ends, and
[commercial use is separate](https://stability.ai/license).
