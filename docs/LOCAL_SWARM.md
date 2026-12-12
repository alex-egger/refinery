# A swarm on your own machine

refinery's swarms and wargames can run wholly on this machine. A model server of your own answers
in a provider's place — nothing leaves the box — and the harness sends a turn's sides at once, so
the server batches them. This page is the runbook: start a server, point refinery at it, prove a
model calls tools, play a game, and prove the whole path with one test.

## What to run it on

The machine this was written on has an AMD Ryzen AI 9 HX 370 (24 threads), 62 GB of memory, a
Radeon 890M iGPU and no NVIDIA GPU. That rules vLLM out — it wants CUDA — and leaves llama.cpp and
mistral.rs, which both run on CPU; llama.cpp also runs on the iGPU through Vulkan, which is about
twice as fast here ([A GPU build](#a-gpu-build)).

Two things matter more than the model's size:

- **The model must file a move, every time.** A side ends its turn by calling `make_move`; a model
  that answers in prose instead leaves "did not move this turn" on the table, and the game plays on
  without it. A whole call written as text (`{"name": "make_move", "arguments": {…}}`) is filed
  as the move it is; prose, a bare move and a call cut off mid-way are not. A chat template that
  *carries* tools is not enough — what matters is whether the model calls the harness's own tool,
  with the harness's own schema — so prove a model before a game uses it:
  [the gate](#the-gate-a-model-must-file-a-move).
- **A turn is minutes, not seconds.** A side reads its instructions, the table so far and its own
  notes, then writes a move. A 3–8B instruct model at Q4 is the sane band.

The models on this machine, in `/home/seneca/python-app/models/`, and what the gate says of each,
over four runs on the Vulkan build of llama.cpp through the router:

| Model | Size | Turn 1 | Long table |
|---|---|---|---|
| `Qwen2.5-7B-Instruct-Q4_K_M.gguf` | 4.7 GB | 12 of 12 | 15 of 15 — one filed from a call it wrote as text |
| `Llama-3.1-8B-Instruct-Q4_K_M.gguf` | 4.9 GB | 12 of 12 | 13 of 13 |
| `qwen2.5-3b-instruct-q4_k_m.gguf` | 2.0 GB | 12 of 12 | 13 of 15 — answers in prose on the odd long table |
| `qwen2.5-1.5b-instruct-q4_k_m.gguf` | 1.1 GB | 7 of 9 | 1 of 7 — prose once the table is long |
| `LFM2.5-8B-A1B-Q4_K_M.gguf` | 4.9 GB | 5 of 9 | 0 of 7 — opens a call it never closes (`make_move {`) |
| `Mistral-7B-Instruct-v0.3-Q4_K_M.gguf` | 4.4 GB | 0 of 9 | 0 of 7 — writes `make_move(...)` as text |

Play on the 7B or the 8B: they filed a move in every sample of every run, at both lengths — the 8B
by calling the tool every time, the 7B with one of its fifteen long-table calls written as text and
filed all the same. The 3b is out of the play set: it passes turn 1 every time and misses the odd
long table, and one missed sample fails a gate run, so a long game on it loses turns. The rest are
kept only as evidence: each looks like a tool-calling model and is not one, and a game on them runs
with empty turns. A model that passes once can fail the next time — the 1.5b and LFM both have —
so run the gate again whenever the server build or the template changes, and before a game uses a
model the gate has not seen.

## Start a server

### llama.cpp

```bash
llama-server \
  -m /home/seneca/python-app/models/Qwen2.5-7B-Instruct-Q4_K_M.gguf \
  --host 127.0.0.1 --port 8080 \
  -c 32768 --kv-unified-per-slot 8192 \
  -np 4 -cb \
  --jinja \
  --cache-prompt --cache-reuse 64 \
  -t 24 -tb 24
```

What each flag buys, and what the server does without it, from the
[server README](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md):

| Flag | What it does | Default |
|---|---|---|
| `-np, --parallel N` | server slots: how many requests are served at once | `-1`, auto |
| `-cb, --cont-batching` | continuous batching: a request joins the batch already in flight | on |
| `--cache-prompt` | keep a slot's KV cache and re-use the prefix the next request shares | on |
| `--cache-reuse N` | the smallest chunk it will re-use by shifting the KV cache | `0` |
| `-cram, --cache-ram N` | MiB of prompt cache held in RAM | `8192` |
| `--cache-idle-slots` | save an idle slot's cache for the next task | on, needs `--cache-ram` |
| `--jinja` | OpenAI-style tool calls, from the model's own template or `--chat-template-file` | on in this build |
| `-c, --ctx-size N` | the prompt context the server holds | `0`, the model's own |
| `--kv-unified-per-slot N` | a context limit per slot; without `-c` it sizes the pool to slots × N | unset |
| `-t` / `-tb` | threads for generation / for prompt processing | `-1` / same as `-t` |

Tool calling needs the jinja template engine. The build on this machine has it on by default;
older builds want `--jinja`, and passing it is harmless either way. `--cache-reuse` is what lets a
slot re-use a prefix that does not start at the very beginning of the new prompt. This build
listens on 9931 unless `--port` says otherwise; the command above pins 8080.

A response carries `usage.prompt_tokens_details.cached_tokens` (and `timings.cache_n`), which is
what a game's close line reads: a game on this server says how many of its tokens the prompt cache
served.

#### A GPU build

A llama.cpp built with `-DGGML_VULKAN=ON` offloads the model to the Radeon 890M with `-ngl 99`, and
on this machine that is about twice as fast as the CPU, both one request at a time and with a
turn's sides in flight together (three concurrent requests on the 3B: 7 s against 14 s). A build
that needs no system packages is a clone and a cmake:

```bash
git clone --depth 1 https://github.com/ggml-org/llama.cpp.git
cmake -S llama.cpp -B llama.cpp/build -DCMAKE_BUILD_TYPE=Release -DGGML_VULKAN=ON -DGGML_NATIVE=ON
cmake --build llama.cpp/build -j 24 --target llama-server llama-bench
./llama.cpp/build/bin/llama-bench --list-devices    # the iGPU, when the Vulkan backend is in
```

Add `-ngl 99` to the server command above. Without a Vulkan ICD and headers already on the box,
point cmake at vendored copies (`-DVulkan_INCLUDE_DIR=…`, `-DSPIRV-Headers_DIR=…`); nothing needs
installing system-wide.

#### Several models at once

The router serves every GGUF in a directory and names each by its file stem, so a scenario can put
one model on each side:

```bash
llama-server --models-dir /home/seneca/python-app/models --models-max 3 \
  -c 131072 --kv-unified-per-slot 65536 -np 3 -cb --jinja \
  --cache-prompt --cache-reuse 64 -t 24 -tb 24 -ngl 99 --host 127.0.0.1 --port 8080
```

`GET /v1/models` lists the ids to name in a scenario's `model`. A GGUF can ship a chat template
with no tools in it at all — the Mistral v0.3 quantisations do — and then the model never sees the
tool schema; `--chat-template-file` (or a `--models-preset` INI naming it for that model) points
it at a tool-aware one. That fixes the template and still may not fix the model: Mistral v0.3
calls a simplified `make_move` and refuses the harness's own.

### mistral.rs

```bash
mistralrs serve -p 1234 --quant 4 -m Qwen/Qwen3-4B
```

- It serves the OpenAI API under `/v1`: `/v1/chat/completions` for chat and tools, `/v1/responses`
  and `/v1/messages`. The API explorer is at `/docs`.
- `model` in a request is `default` for the only loaded model, or the model-card ID that
  `GET /v1/models` lists.
- Tool calling needs a model and a chat template that support it; some models want the template
  named outright (`--jinja-explicit <file>`).
- Do not start it with `--agent`, `--enable-shell`, `--enable-search` or `--enable-code-execution`.
  Those make the server run tools itself; refinery runs its own tools and wants the calls back.

[Serving an OpenAI-compatible API](https://docs.mistralrs.dev/guides/serve/openai-compatible-apis/)
and [Tool calling](https://docs.mistralrs.dev/guides/agents/tool-calling-basics/) are the pages.

### Not the engine refinery starts

`provider = "local"` is a different thing: refinery starts a mistral.rs of its own (release v0.9.5)
on `127.0.0.1:18421` — `REFINERY_LOCAL_PORT` moves it — serving the chat model that answers,
LFM2.5-1.2B-Instruct unless another was named, and `/model` refuses anything else on that provider. A game wants a server
you started, reached as `compatible`, so that a scenario's per-side `model` can pick a model off it.

## Point refinery at it

`.env.toml` in the directory you run from:

```toml
personal = "local"                     # a key is required in the file; a bare server ignores it
provider = "compatible"
or_url = "http://127.0.0.1:8080/v1"    # the server's /v1
route = "chat"                         # the default for an address on this machine; named anyway
model = "/home/seneca/python-app/models/Qwen2.5-7B-Instruct-Q4_K_M.gguf"   # an id as GET /v1/models lists it; mistral.rs takes "default"

[wargame]
max_tokens = 250000                    # a local server prices nothing, so tokens are the cap
```

Check that the server answers, and what it calls the model:

```bash
curl -s http://127.0.0.1:8080/v1/models
```

Then `cargo run --release --locked`, and `/wargame strait` in a tab. The card names the caps the
game will run to. Rule each table yourself with `<n> ok|part|fail - reason`, or hand the tables to
the white cell with `/game auto` — it is a leaf of the game and runs on the same server. The line
the game closes with says why it stopped, the dollars (none, on a server that prices nothing), the
tokens its runs read and wrote, and how many of those the server's cache served. The log is
`wargames/<slug>-<date>-<id>.md` in the workspace.

## The gate: a model must file a move

Every model passes this before a game uses it. It runs a side's real leaf — the real tool set, the
real `make_move` schema — and fails unless every sample files a move, so a model that files one
only now and then is refused. It asks twice over: on turn 1, with a one-line brief, and against a
long table — the same leaf under a side's real instructions, handed the prompt of turn 21 of a
thirty-turn game with sixty ruled moves behind it — because misses begin once the table in front
of a side is long, and turn 1 does not show that. A move filed from a call the model wrote as
text counts, and the count says how many came that way, so a model that never calls the tool is
not passed off as one that does. Like the smoke test it needs a server, so it is ignored by
default:

```bash
REFINERY_LOCAL_SMOKE=http://127.0.0.1:8080/v1 \
REFINERY_LOCAL_SMOKE_MODEL=<an id /v1/models lists> \
  cargo test a_model_on_a_server_of_your_own_calls_the_move_tool -- --ignored --nocapture
```

It prints `3 of 3 runs on turn 1 (0 written as text), and 1 of 1 on a long table (0 written as
text), filed a move` and passes, or the prose the model wrote instead and fails.
`REFINERY_LOCAL_SMOKE_SAMPLES` says how many samples to run on turn 1, three by default, and
`REFINERY_LOCAL_SMOKE_LONG_SAMPLES` how many to run against the long table, one by default; zero
leaves the long table out. Run it for every new model, and for a model already on the box whenever
the server build or the template changes: this is the check that keeps a side from silently never
moving.

A game asks the same question at its own start. Before the first turn it runs one side's leaf on
every model the game will use — each side's own, and the environment's for the white cell and the
after-action — and refuses to start on one that files no move. The gate is still what you run on
a model before you use it, and at length; the probe is what keeps a game off a model nobody
gated. Against a server, `cargo test a_game_on_a_server_of_your_own_probes_its_models --
--ignored --nocapture` runs the probe alone.

## The smoke test

`cargo test` never runs this one: it needs a server, so it is ignored.

```bash
# The model id is what `curl .../v1/models` prints; this build names a model by its path.
REFINERY_LOCAL_SMOKE=http://127.0.0.1:8080/v1 \
REFINERY_LOCAL_SMOKE_MODEL=/home/seneca/python-app/models/Qwen2.5-7B-Instruct-Q4_K_M.gguf \
  cargo test a_game_on_a_server_of_your_own_plays_out -- --ignored --nocapture
```

It plays one turn of a two-sided game with the real runner and no store: each side is a briefed run
against your server, the test rules every move `ok` as the table arrives, and it asserts that a
side filed a move, that the game played out, and that the server counted tokens. It writes nothing
to the workspace, and it prints the close line — reason, tokens, cached tokens — so a run you did
not watch still says what happened. Without `REFINERY_LOCAL_SMOKE` it says it is skipping and
passes, so `--ignored` stays safe to run across the workspace.

A long game through the whole path — a store that keeps the moves, the white cell as the referee,
and the after-action leaf at the end — is the same shape with the turns turned up:

```bash
REFINERY_LOCAL_SMOKE=http://127.0.0.1:8080/v1 \
REFINERY_LOCAL_SMOKE_MODEL=<an id /v1/models lists> \
REFINERY_LOCAL_SMOKE_TURNS=30 \
  cargo test a_long_game_on_a_server_of_your_own_plays_out -- --ignored --nocapture
```

Each long game opens a store of its own — a file under the system temp directory named for
`REFINERY_LOCAL_SMOKE_SLUG` and the process — so several can run side by side without one treading
on another's database. The file is removed when the game closes.

## Batching, prefix caching and the KV cache

- **Batching.** A turn sends one request per side at once, and each run holds a permit from the
  subagent pool, so the server sees a turn's sides together and merges them into shared forward
  passes. Give it at least as many slots as the game has sides — plus the white cell's runs when
  `/game auto` is on — and leave continuous batching on. refinery's own ceiling on runs in flight
  is `LOOP_MAX_CONCURRENT_SUBAGENTS` (32 by default).
- **Prefix caching.** A side's prompt is ordered so the text every side shares comes first — the
  rules and the method — then its private brief and its own notes, and the turn line last. A
  server that caches the head of a prompt serves that head from its KV cache instead of reading it
  again. The one place a game's prompts stop sharing a head is the moves table: a ruling lands in
  an earlier move's row, so the table re-renders those rows and the prefix breaks at the last
  turn's rows.
- **The KV cache** is the server's memory of a prompt's attention state, kept per slot. On
  llama.cpp `--cache-ram` is how much of it may sit in RAM, `--cache-idle-slots` keeps an idle
  slot's cache for the next request, and `--kv-unified-per-slot` bounds what one slot may hold.

## When it does not work

| What you see | What it is |
|---|---|
| The game will not start: `` `x` filed no move `` | The start probe found a model that does not call the harness's tool. Run the gate on it; a model the gate fails is not for games. |
| Every side "did not move this turn" | Tool calling is off (`--jinja` on llama.cpp, a tool-capable template on mistral.rs), or the model is too small to call a tool. Run the gate. |
| A side's note reads `make_move(` or opens a JSON block it never closes | The model is writing its move as text instead of calling the tool, and not as a whole `{"name": "make_move", "arguments": {…}}` call — that one is filed as the move. It is not a tool-calling model for this schema, whatever its template says. Run the gate. |
| A 500 with `Unexpected empty grammar stack` | llama.cpp's tool grammar throws when a model starts writing a tool call as text. Same cause, and the same cure. |
| A 404 on `/v1/responses` | The route: set `route = "chat"`. |
| A 400 about the model | `model` must be an id `GET /v1/models` lists; mistral.rs takes `default`. |
| The close line says 0 tokens | The server reports no usage, so no token cap can bound a game on it. |
| A turn takes many minutes | CPU inference: a smaller model, fewer slots, a GPU build, or a shorter scenario. |
