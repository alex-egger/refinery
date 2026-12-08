# A swarm on your own machine

refinery's swarms and wargames can run wholly on this machine. A model server of your own answers
in a provider's place — nothing leaves the box — and the harness sends a turn's sides at once, so
the server batches them. This page is the runbook: start a server, point refinery at it, play a
game, and prove the whole path with one test.

## What to run it on

The machine this was written on has an AMD Ryzen AI 9 HX 370 (24 threads), 62 GB of memory and no
NVIDIA GPU, so everything here is CPU inference. That rules vLLM out — it wants CUDA — and leaves
llama.cpp and mistral.rs, which both run on CPU.

Two things matter more than the model's size:

- **The model must call tools.** A side ends its turn by calling `make_move`; a model that never
  calls a tool leaves "did not move this turn" on the table, and the game plays on without it.
- **A turn is minutes, not seconds.** A side reads its instructions, the table so far and its own
  notes, then writes a move. On CPU a 3–8B instruct model at Q4 is the sane band, and a two-sided
  turn takes a few minutes.

Three models are already on this machine, in `/home/seneca/python-app/models/`:
`qwen2.5-1.5b-instruct-q4_k_m.gguf` (1.1 GB), `qwen2.5-3b-instruct-q4_k_m.gguf` (2.0 GB) and
`LFM2.5-8B-A1B-Q4_K_M.gguf` (4.9 GB). All three carry a tool-calling chat template — the Qwen2.5
pair writes `<tool_call>` blocks and the Liquid model `<|tool_call_start|>` — so a side can file
its move on any of them; the 3B is the one to try first.

## Start a server

### llama.cpp

```bash
llama-server \
  -m /home/seneca/python-app/models/qwen2.5-3b-instruct-q4_k_m.gguf \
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
on `127.0.0.1:18421` — `REFINERY_LOCAL_PORT` moves it — serving one small model,
LFM2.5-1.2B-Instruct, and `/model` refuses anything else on that provider. A game wants a server
you started, reached as `compatible`, so that a scenario's per-side `model` can pick a model off it.

## Point refinery at it

`.env.toml` in the directory you run from:

```toml
personal = "local"                     # a key is required in the file; a bare server ignores it
provider = "compatible"
or_url = "http://127.0.0.1:8080/v1"    # the server's /v1
route = "chat"                         # the default for an address on this machine; named anyway
model = "/home/seneca/python-app/models/qwen2.5-3b-instruct-q4_k_m.gguf"   # an id as GET /v1/models lists it; mistral.rs takes "default"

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

## The smoke test

`cargo test` never runs this one: it needs a server, so it is ignored.

```bash
# The model id is what `curl .../v1/models` prints; this build names a model by its path.
REFINERY_LOCAL_SMOKE=http://127.0.0.1:8080/v1 \
REFINERY_LOCAL_SMOKE_MODEL=/home/seneca/python-app/models/qwen2.5-3b-instruct-q4_k_m.gguf \
  cargo test a_game_on_a_server_of_your_own_plays_out -- --ignored --nocapture
```

It plays one turn of a two-sided game with the real runner and no store: each side is a briefed run
against your server, the test rules every move `ok` as the table arrives, and it asserts that a
side filed a move, that the game played out, and that the server counted tokens. It writes nothing
to the workspace, and it prints the close line — reason, tokens, cached tokens — so a run you did
not watch still says what happened. Without `REFINERY_LOCAL_SMOKE` it says it is skipping and
passes, so `--ignored` stays safe to run across the workspace.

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
| Every side "did not move this turn" | Tool calling is off (`--jinja` on llama.cpp, a tool-capable template on mistral.rs), or the model is too small to call a tool. |
| A 404 on `/v1/responses` | The route: set `route = "chat"`. |
| A 400 about the model | `model` must be an id `GET /v1/models` lists; mistral.rs takes `default`. |
| The close line says 0 tokens | The server reports no usage, so no token cap can bound a game on it. |
| A turn takes many minutes | CPU inference: a smaller model, fewer slots, or a shorter scenario. |
