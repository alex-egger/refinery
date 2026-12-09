# Local swarm concurrency — calibration and groundwork

Measured 2026-12-08 on the development machine. This is groundwork for making subagent
concurrency adapt to the host instead of defaulting to a fixed number.

## Bottom line

On this machine, **realistic agent-shaped concurrency buys about 1.8x, not 4x.** Earlier
measurements that suggested 4x were inflated by prompt caching (see *Two pitfalls*).

The concurrency machinery in the swarm is correct and tested. The limit is the host.

## Hardware

| | |
|---|---|
| CPU | AMD Ryzen AI 9 HX 370, 12 cores / 24 threads |
| GPU | AMD Radeon 890M — **integrated** (`PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU`) |
| VRAM | none; weights stream from system DDR |
| RAM | 62 GB |
| Model | Qwen2.5-7B-Instruct-Q4_K_M, 4.4 GB on disk |
| Server | llama.cpp, Vulkan, `--n-gpu-layers 99 --cont-batching` |

An integrated GPU has no dedicated memory, so a decode step must stream the whole 4.4 GB
model through system RAM. At one stream that is ~17 tok/s x 4.4 GB, close to dual-channel
DDR5 peak — single-stream decode is bandwidth-bound. Batching amortizes the weight read,
which is why concurrency helps at all.

## Two pitfalls that invalidated earlier runs

Both were harness bugs, not machine behaviour. Recording them so they are not repeated.

1. **Readiness gate too weak.** `GET /v1/models` answers before the model can serve
   completions, so a benchmark firing on that signal gets HTTP 503 for every request.
   Gate on a real completion succeeding, not on a metadata endpoint.
2. **Prompt cache inflates concurrency.** With `--cache-prompt --cache-reuse 64` and
   *identical* prompts, every request after the first hits the cache. That produced
   "8 agents in 6.3s" — a 4x speedup that was cache reuse, not parallelism. Real swarm
   agents have distinct task packets. **Always vary the prompt per request.**

## Calibration method

Agent-shaped workload, distinct per request:

- ~3,000 prompt tokens: worker system prompt + 8 tool schemas + a task packet with a
  6-file context manifest
- up to 250 output tokens; the model emits a tool call and stops early (~100-140 actual)
- temperature 0, `--cont-batching`, one model resident, all other servers stopped
- prompt varied per request by seed so the cache cannot carry the batch

## Results

`--parallel 3`:

| n | wall | median latency | total tok/s | agents/s |
|---|---|---|---|---|
| 1 | 12.67s | 12.67s | 255 | 0.079 |
| 2 | 23.65s | 23.65s | 268 | 0.085 |
| 4 | 45.09s | 35.56s | 288 | **0.089** |
| 6 | 75.16s | 42.59s | 255 | 0.080 |
| 8 | 95.27s | 71.13s | 266 | 0.084 |

`--parallel 6`:

| n | wall | median latency | total tok/s | agents/s |
|---|---|---|---|---|
| 1 | 15.35s | 15.35s | 204 | 0.065 |
| 2 | 33.43s | 33.43s | 197 | 0.060 |
| 4 | 35.56s | 25.39s | 346 | 0.112 |
| 6 | 56.04s | 45.83s | 338 | 0.107 |
| 8 | 68.42s | 60.08s | 370 | **0.117** |

`--parallel 8`:

| n | wall | median latency | total tok/s | agents/s |
|---|---|---|---|---|
| 1 | 10.64s | 10.64s | 289 | 0.094 |
| 2 | 30.65s | 30.65s | 204 | 0.065 |
| 4 | 58.23s | 58.07s | 219 | 0.069 |
| 6 | 57.98s | 53.87s | 326 | 0.103 |
| 8 | 73.70s | 55.75s | 343 | 0.109 |

### Reading the numbers

- **Best: `--parallel 6` at n=8 — 0.117 agents/s, ~1.8x over a single agent.**
- `--parallel 3` barely scales at all: 0.079 to 0.089 from n=1 to n=4 (1.13x).
- `--parallel 8` is *worse* than `--parallel 6`. More slots shrink the per-slot KV pool
  and add contention without adding throughput.
- Total token throughput sits at **200-370 tok/s regardless of n**. The machine has a fixed
  processing budget; extra agents mostly add latency, not work.
- Run-to-run variance is comparable to the gaps between configurations. Treat any single
  cell as +/- 20%, and re-measure before committing a default.

### The practical setting

For this host: **`--parallel 6`, `LOOP_MAX_CONCURRENT_SUBAGENTS=6`.** Expect ~1.8x, and
expect each additional agent to cost latency rather than to add throughput.

## The discovery signal

`GET /slots` on a llama.cpp server returns an array whose **length is the slot count**.
Verified live: it reported 3 for `--parallel 3` and 8 for `--parallel 8`.

This is the authoritative concurrency ceiling for a llama.cpp server, and it is free.
It is a far better signal than core count: this machine has 24 threads and an optimal
N of 4-8, so a core-based heuristic overshoots by 3-6x.

## Proposed controller

1. **Discover.** Probe `GET /slots`; use `len()` as the ceiling. Clamp to [1, 32].
2. **Never infer from cores.** Core count says nothing about an integrated GPU or a
   rate-limited API.
3. **Adapt at runtime.** AIMD: additive increase while aggregate throughput improves,
   multiplicative decrease on 429 or timeout. There is already a 429 pacer to build on.
4. **Branch by regime.**
   - llama.cpp local — `/slots` discovery, then AIMD
   - mistral.rs CPU path — no `/slots`; expect 1-2, calibrate by measurement
   - cloud providers — rate limits, not slots; AIMD purely on 429s

## Integration points

| What | Where |
|---|---|
| The semaphore, default 32, read once | `src/swarm/delegate/state.rs:377` |
| Permit acquisition | `src/swarm/delegate/runner.rs:249`, `:498` |
| 429 pacer that could feed AIMD | `src/budget/hook.rs:376` |
| Local tool ceiling (blocks the swarm) | `src/catalog/profiles.rs` |
| Root ceiling intersection | `src/catalog/root_set.rs` |
| Local server port | `crates/base/src/local.rs` |

`SUBAGENT_SEMAPHORE` is a `LazyLock`, so `LOOP_MAX_CONCURRENT_SUBAGENTS` is read exactly
once at first use and can never adapt afterwards. Making the limit dynamic means replacing
the static semaphore with a resizable one, or wrapping acquisition in a controller that
owns the permit count.

## The blocker that is not about capacity

Throughput was never what stops a local swarm. By default `ModelSpec::Local` is capped at
seven tools in `src/catalog/profiles.rs` and none of them are `delegate_task`,
`swarm_orchestrate` or `escalate_blocker`, so a local-model root is never offered the tools
that start a swarm and a worker can never report a blocker.

That was a policy decision, not a capacity one, and it is now a switch rather than a
constant: `swarm.local_orchestration` — `/swarm local-orchestration on`, or
`swarm_orchestrate(action: 'config', local_orchestration: true)` — adds exactly those three
tools to the local ceiling. The price is about 14 KB of schema, roughly 3,500 tokens a turn,
so it stays off until an operator pays it deliberately.

With it off the capacity answer stands: about 6 concurrent, for about 1.8x.

## Open questions

- Does the optimum shift with much longer prompts? Prefill measured 247 tok/s against
  17.5 tok/s decode, so a 15k-token context is a different regime from the 3k measured
  here. Re-calibrate at the real prompt length before fixing a default.
- Does `--parallel 5` or 7 beat 6, or is 6 a plateau? Only 3, 6 and 8 were measured.
- Is a second server ever worth it? Cross-server measured *worse* than one server with
  more slots, because each server streams its own weights with no shared batching.
