# TUI: keybindings, commands, and request resilience

The inline viewport is a **scrolling transcript** with no frame around it: tool calls are one `● name  args` line with their dim results under them, assistant text is plain Markdown, and rows scroll into the terminal's own scrollback as they overflow. The only chrome is a rounded **input box** and one **status line** beneath it. While a turn runs, a live region grows above the input box (streaming text, tool activity, and a per-subagent table during a fan-out) and the status line reads as `⠇ running grep · 3.1s · esc interrupt`; when idle it shows the keys that apply, and on the right it always carries the session facts: `Ln:Col` in Normal mode, cache hit rate, `2/3 tabs ▶`, `▲ N unverified`, verbosity, the short model name, tokens, and spend.

![A turn in progress: the prompt, a tool call with its result, and the status line](../assets/turn.png)

![Three research subagents in the live table during a fan-out](../assets/fan-out.png)

## Startup

While the model, tools, and MCP servers are being built, the wordmark resolves out of static. It holds
for at least 2.2 seconds so it can be read, any key skips it once the agent is ready, and the welcome
card reports how long the agent actually took.

![The startup splash](../assets/splash.png)

## Concurrent tabs (Workbench)

Independent interactive sessions run concurrently in one harness. Each tab owns its
conversation history, streaming/queued turns, prompt draft, token/USD accounting, and
verification scope; a turn in one tab does not block turns in another. Running, queued,
and unread markers are tracked per tab in the status line (`2/3 tabs ▶` means another tab
is busy), and background-tab completions
are surfaced without stealing the active view. Cancelling a turn always uses the scope
of the tab that started it, even when other tabs have turns running.

| Tab command | Alias / key | Purpose |
| :--- | :--- | :--- |
| `/tab new [title]` | `/tabnew`, `Ctrl+T` | Create an independent tab (optionally titled) |
| `/tab switch <id>` · `/tabnext` · `/tabprev` | `/tabselect <id>`, `Ctrl+Tab` / `Ctrl+Shift+Tab`, `gt` / `gT` (Normal) | Switch active tab |
| `/tab rename <title>` | `/tabrename <title>` | Rename the active tab |
| `/tabs` · `/tab list` | `F2` palette | List tabs with running/queued/draft/unread state |
| `/tabclose [id]` | `/tab close [id]` | Close an idle tab by id (defaults to active); refuses if it still owns turns, queued prompts, subagents or swarm jobs |

## Modal Keybindings

| Mode / Key | Action |
| :--- | :--- |
| **`Insert` Mode** (default) | Steady bar cursor; type directly with Readline shortcuts (`Ctrl+A/E/U/K/W`) |
| `Esc` / `Ctrl+[` | Switch from `Insert`/`Command` → `Normal` mode; in `Normal`, cancel pending chord or active stream |
| `Alt+R` (or `:retry`) | Skip an active `429` / transient backoff sleep and retry immediately |
| `Enter` | Submit prompt from `Insert` or `Normal` (queues prompt if a turn is streaming) |
| `Alt+Enter` / `Shift+Enter` / `Ctrl+J` | Insert newline in composer |
| `Ctrl+P` / `Ctrl+N` or `↑` / `↓` | Navigate prompt history (stashes unsent draft) or move across lines |
| **`Normal` Mode** (`Esc`) | Steady block cursor; supports numeric counts (`2dd`, `3w`, `5j`) |
| `h` `j` `k` `l` · `w` `b` `e` · `0` `^` `$` | Character, line, word, and line-boundary motions |
| `gg` / `G` · `%` · `f` `F` `t` `T` | Buffer start/end, matching bracket jump, and character find/till motions |
| `i` `I` `a` `A` `o` `O` | Enter `Insert` mode at cursor, line start/end, or open newline below/above |
| `dd` `dw` `d$` `D` · `cc` `cw` `C` `s` `S` | Linewise & motion-scoped delete / change operators (into yank register) |
| `x` `X` · `r<ch>` · `~` · `J` | Delete char, replace char, toggle case, or join lines |
| `yy` `Y` `yw` · `p` `P` | Yank lines/motions and paste after/before cursor |
| `u` / `Ctrl+R` | Multi-step undo / redo |
| `:` | Enter **Ex Command Mode** (`:q`, `:w`, `:d`, `:help`, `:tools`, `:v`, `:model`, `:c`, `:clear`) without losing an unsent draft |
| `ZZ` / `ZQ` · `Ctrl+C` | Submit-or-exit / quit immediately · Global interrupt (cancel stream, clear draft, or exit) |

## Slash & `:ex` Commands

| Command | Ex Alias | Description |
| :--- | :--- | :--- |
| `/help` (`/h`, `/?`) | `:h`, `:help` | Show commands and Vim/Readline keybindings |
| `/model [kimi\|glm\|cheap\|<id>]` | `:m`, `:model` | View or switch active model preset / custom model ID live |
| `/v [verbose\|full\|compact]` | `:v` | Cycle or set reasoning & tool output verbosity |
| `/tools` | `:tools`, `:ls` | List connected MCP servers (with counts) and all registered tools |
| `/status` | — | Compare build/current Git revisions and source fingerprints; show whether restart is required |
| `/mcp [status]`, `/mcp discover [server\|*]` | `:mcp` | Inspect or incrementally discover MCP servers and refresh active tool schemas |
| `/s [raw]` (`/p`) | `:s`, `:history` | Inspect conversation history summary (`:s raw` for full `Debug` dump) |
| `/c` (`/compact`) | `:c`, `:compact` | Compact history to recent turns aligned cleanly to a user turn boundary |
| `/context` (`/tokens`) | — | Inspect context tokens, system prompt & tool schema costs, message distribution, tombstone/folded counts, largest contributors, and watermark limits |
| `/tab new [title]` · `/tab switch <id>` · `/tabs` · `/tabclose [id]` | — | Create, switch, list, and safely close concurrent tabs (see above) |
| `/clear` (`/reset`) | `:clear` | Clear conversation history (`:d` clears only the composer draft) |
| `/swarm` · `/convoy` · `/refinery` | — | Configure swarms, inspect/pause/resume per-Convoy supervisor, create/inspect/dispatch Convoys, run the Refinery |
| `/escalations` · `/worktrees` | — | Review blockers and managed Git worktrees (`/worktrees prune` is Mayor-only) |
| `/tasks [cancel <id>]` (`:tasks`) | — | List or cancel delegated subagents |
| `/q` (`/quit`, `/exit`) | `:q`, `ZQ` | Exit the harness and print session token/cost summary |

## LLM request resilience

- **Structured `serde` Error Classification (`llm_retry.rs`)**: Unwraps nested OpenRouter, OpenAI, Gemini, and Anthropic JSON error envelopes into actionable categories (`RateLimited` `429`, `ProviderOverloaded` `5xx`/`529`, `NetworkTransient`, `ContextLengthExceeded` `413`, `AuthInvalid` `401`/`403`, `InsufficientCredits` `402`) with `💡 tip:` remediation advice.
- **Automatic `429` Backoff Sleeps + Step Recovery (`agent/turn.rs`)**: Honors `Retry-After`, `X-RateLimit-Reset*` (epoch, seconds, `ms`, or compound `1m12.5s`), and inline `"retry in Xs"` hints with jittered exponential backoff (up to 6 retries for `429`, 4 for `5xx`/network). Renders a live animated countdown bar in the TUI (`Alt+R` or `:retry` to retry immediately; `Esc`/`Ctrl+C` to cancel) and resumes multi-turn tool chains from the last completed tool result without re-running finished edits.
- **Adaptive Burst Pacing & 90s Stream Watchdog**: Automatically smooths back-to-back request bursts after a `429` (`AdaptiveRatePacer`) and interrupts/retries silently stalled HTTP/SSE streams after 90 seconds of inactivity.
