# Benchmarks

`refinery bench` times the harness's own hot paths against the current workspace (the directory
you run it from). It warms up once, then picks an iteration count so each benchmark spends
roughly 0.3–1 s in the code (`--quick` shortens that), and prints a median and a p95 over the
per-iteration samples. `--json` prints the same numbers as one JSON object with times in
microseconds. No model, no network, no credentials; the harness is a sorted `Vec<Duration>`.

```bash
cargo run --release --locked -- bench            # from the repo root, or anywhere
cargo run --release --locked -- bench --quick    # fewer iterations
cargo run --release --locked -- bench --json
```

## What each benchmark measures

| benchmark | what runs |
|-----------|-----------|
| `mount` | `ToolRegistry::new_lazy(&[])` — the native-only registry with no MCP servers. Every native tool the root mounts is mounted here; the row says how many. |
| `grep` | `grep_compact("fn ", Some("src"), …, max_matches = 200, compact = true)` over the workspace's `src` directory. 200 is the tool's cap, the most one call can return, so the walk is stopped by the cap and by nothing else. |
| `read_file` | One full `read_file` span (`ranges` covering the whole file) through rig's `Tool` trait, on the largest Rust file in the workspace. |
| `file_outline` | The `file_outline` tool on that same largest file. |
| `diff` | `compute_line_diff` between as much of that file as 1,800 lines and a copy with every 25th line changed and every 100th deleted, then `build_hunks` and `FileDiff::render_unified`. 1,800 is the most that stays under the diff's own 4M-cell LCS cap; a bigger file takes the whole-file fallback instead, which is not the path worth timing. |
| `anchors` | `LineHash::compute` over every line of every workspace Rust file; the lines are collected once outside the timed section. |
| `prune` | `prune_messages_with_options` over a synthetic history of 402 messages (user text, assistant text, ~4 KB tool results), built with the same message shapes the prune tests use. |
| `convoy` | `validate_convoy_specs` over 200 tasks with two pairwise-disjoint `touch_paths` each. |
| `render` | `markdown_to_owned_lines` plus `wrap_lines_to_rows` at width 110 on a ~200-line document with headings, lists, a table, and code fences. |
| `tokens` | `estimate_context_accounting` over the same 402-message history: history analysis plus active tool schemas. The fixed cost of a root request, the prompt and the tool schemas, is reported once under the table. |
| `recall` | `recall_in` over a store of 1,000 notes in a temporary file, for the query "cargo test commit". Two of the notes hold every word and four hundred hold two, so the search ranks twice: by every word, then by pairs. The store is built once outside the timed section and the file is removed after. |
| `source_search` | `source_search_in` over a store of 1,000 pages in a temporary file, for the query "radar acquisition range". Eight pages hold every word and three hundred hold one or two. The store is built once outside the timed section and removed after. |
| `ioc_extract` | `extract` over 200 KB of text in which every kind of indicator is scattered: addresses from the blocks kept for documentation, hosts under `.test`, URLs, three kinds of hash and CVE identifiers. |
| `ach` | `layout` and `diagnostics` over a matrix of twenty rows of evidence against six hypotheses, every cell rated: the grid as `/ach` draws it, and the rows and the cells that would change the leader. |

## Recorded run

Release build, repo root (the refinery source tree itself: 494 Rust files, 145,179 lines). The
table is the middle of five runs, taken on a laptop that was also running a desktop; a quieter
machine gives the same numbers or slightly better ones.

```
benchmark       work                                 iters     median        p95
mount           76 tools                              1398     184 us     213 us
grep            200 matches, 41 files                  614     706 us     739 us
read_file       1963 lines, 73399 bytes               1309     288 us     320 us
file_outline    47 lines                              2159     186 us     201 us
diff            72 hunks, 629 lines, 18825 bytes        92    3.98 ms    4.25 ms
anchors         145179 lines                           179    2.70 ms    2.78 ms
prune           402 messages                           642     555 us     580 us
convoy          200 tasks                             8192      11 us      11 us
render          243 rows                               121    1.53 ms    1.59 ms
tokens          152988 tokens                          161     103 us     162 us
recall          1000 notes, 5 found                    150     549 us     785 us
source_search   1000 pages, 8 found                    582     615 us     709 us
ioc_extract     200090 bytes, 4090 indicators          109    3.38 ms    3.51 ms
ach             20 rows, 6 columns, 4 lines           3048     112 us     125 us

system prompt + tool schemas: 13035 tokens (fixed, not timed: the prompt 3005, 35 tools' schemas 10030)
```

Machine: AMD Ryzen AI 9 HX 370 w/ Radeon 890M, 12 cores / 24 threads, Linux x86_64,
rustc 1.100.1. The largest file was and is the delegate tests, today at
`src/swarm/delegate/tests.rs` (1,963 lines), which `read_file`, `file_outline`,
and `diff` pick up.

Read together: every tool call costs the harness under a millisecond. The rows above a
millisecond are whole passes — `diff`, which is a 3.2M-cell edit script; `anchors`, an anchor
for every one of 144k lines; `render`, a transcript drawn to 243 rows; and `ioc_extract`, 200 KB
of text read for indicators, 4,090 of them found. Mounting the 76 native tools takes 184 µs.
`recall` is one SQLite FTS5 query over a thousand notes, ranked twice.

The three rows the second wave added — a search over a thousand stored pages, 615 µs; 200 KB of
text read for indicators, 3.38 ms; an ACH matrix of twenty rows by six columns laid out and read
for what would change its leader, 112 µs — sit where the rest do.

The fixed cost of a root request is counted in both its parts under the table: the prompt's text
is 3,005 tokens, and the 35 tools a Standard root session is offered on the default model add
10,030 in their schemas, 13,035 together. The figure recorded here before — 2,560, then 2,626,
then 3,005 — was the prompt's text alone: the row said "with the tool schemas" and counted only
the prompt. It counts both now.

## Start and memory

`refinery swarm --headless '{"action":"health"}'` from the repo root: the binary starts, reads its convoy
state, prints it, and exits.

| | |
|---|---|
| start to exit, median of 30 | 4.99 ms |
| p95 | 5.24 ms |
| peak RSS | 13.20 MiB |
| release binary, as cargo builds it | 58.8 MB |

Timed with `perf_counter` around each child; the RSS is the child's `ru_maxrss`, taken from a
fresh interpreter per run so that it is that run's alone. Warm starts: the binary was in the page
cache. Not stripped; a stripped build is smaller.

Earlier sets of thirty on the same machine gave 6.2, 5.3 and 4.9 ms, the first while other work
was running, and a smaller build measured in the same minutes as the 6.2 started in 5.7–5.9 ms.
Most of the distance between such sets is the machine's state in the moment, not the binary's
size. The README says five, and the memory figure rounds up to a whole megabyte.

## The local model, with no key

With no API key, refinery downloads an inference engine (mistral.rs) and a model
(LiquidAI/LFM2.5-1.2B-Instruct, GGUF, Q4_K_M) and serves them on `127.0.0.1`. The figures below
are the engine's own per-request log, read after prompts typed into the TUI on the same machine,
on the CPU alone (F32 activations, f16 KV cache), while the machine was shared with other work.

| | |
|---|---|
| decode | 44–59 tokens/s, over 28 requests; the three longest answers (159, 348, and 513 tokens) ran at 54.6, 49.8, and 59.2 |
| prefill, first request of a session | 560–680 tokens/s (337 in the one run that overlapped a heavy load) |
| first token, first request | about 4.5 s, for a 2,900-token prompt (system prompt, seven tool schemas, the question) |
| later turns | the engine's prefix cache takes the repeated prompt: three follow-up requests in one conversation reported 15,000–32,000 tokens/s of prefill. The request after a drawn picture did not hit it. |

## A picture, with no key

`image_gen` with `engine: "local"` downloads stable-diffusion.cpp and SD-Turbo and draws on the
CPU. A 512×512 picture took 12.7–13.2 s, the first one of a session (engine start and a 2.5 GB
model load included) no longer than the second.

## What this is, and is not

This is a warm-cache, single-machine measurement of the harness's own Rust code paths on one
workspace, and of one small model on one laptop's CPU. It is not a model benchmark in the sense
of quality, not a cross-machine comparison, and says nothing about a hosted model's latency. The
point of `refinery bench` is a cheap regression tripwire: if a change makes `read_file` or
`prune` ten times slower, it shows without any setup.
