# TUI: keybindings, commands, and request resilience

The inline viewport is a **scrolling transcript** with no frame around it: tool calls are one `● name  args` line with their dim results under them, assistant text is plain Markdown, and rows scroll into the terminal's own scrollback as they overflow. Every row the agent writes stands behind a dim rule in the first column, so a turn reads as one block.

![A turn in progress: tool calls with their results, Markdown as it streams, and the deck](../assets/turn.png)

The only chrome is a rounded **input box**, one **status line** beneath it, and, on a rule at the top-left of the window, the **factory**: a brick works under a sawtooth roof, a tall stack beside it and a yard in front, drawn in flat 8-bit blocks. The deck over the box says what is going on: a refinery verb while the model thinks (`distilling · 2.2s · step 2/300`), the running tool and how long it has taken (`grep · 1.1s`), how many subagents are out, the countdown when a rate limit backs off, the keys that apply when idle, and a gauge of how full the context is. Its two windows are its eyes and its door is its mouth, and the door is the status light: dark when idle, breathing flame while the agent thinks, quick while it works. While it works the stack puffs smoke and the yard turns out crates, faster while subagents are out; a finished turn ships green ones, and an error lights the flare on the stack. On a terminal too small for the deck, the same lines move into the status line.

While a turn runs, a live region grows above the input box: streaming text, tool activity, and a per-subagent table during a fan-out. The status line carries the session facts on the right: verbosity, the model, tokens, and spend.

![Three research subagents in the live table during a fan-out](../assets/fan-out.png)

## Permissions

Nothing the model can call runs on its own word. A read, a write, a build, a subagent, a fetch: the
call appears above the input box with what it is about, and nothing else is typed until it is
answered. `y` allows it once, `a` allows that tool for the rest of the run, and `n` or `Esc`
refuses it. The model is told that you refused, and not to call the tool again unless you ask. A
call that waits ten minutes refuses itself.

![A grep call waiting for the user's answer, after two reads were allowed](../assets/permissions.png)

A tool other than `shell` reads like this: `grep wants to search for:` over
`path src · pattern pub (async )?fn run`, then `y once · a always for grep · n or esc
refuse`. The summary is made of the call's arguments: a long value shows its first line, cut short,
and a list of tasks shows what each one is. The deck under it says `waiting for you`, for how long
the call has waited, and repeats the keys.

`shell` keeps its own prompt, with the command, its working directory and its time limit. It asks
every time: a command is arbitrary, so `a` does nothing there and it cannot be allowed up front.
Subagents and headless runs never get the tool.

![A shell command waiting for the user's answer](../assets/approval.png)

An answer has to stand on its own. A key that follows other keys within 400 ms is a letter of a
sentence, not an answer, so a prompt that comes up while you type is not answered by your next
letter. Those letters are dropped like every other key while a call waits, and the call keeps
waiting for one that stands alone.

`/permissions` lists the tools this session offers by class, with the answers that hold, and takes
one up front: `/permissions allow reads`, `/permissions block delete_file`, `/permissions ask grep`,
or `/permissions reset`. A tool's own answer wins over the one for its class.

| Class | Asks before | Tools |
| :--- | :--- | :--- |
| `read` | reading the workspace | `read_directory`, `read_file`, `file_outline`, `code_context`, `grep`, `inspect_crate`, `find_symbol`, `ast_query`, `workspace_diff`, `pdf_read`, `csv_profile`, `spc_chart`, `image_read`, `host_audit`, `xlsx_read`, `skill`, `recall`, `source_search`, `source_open`, `library_search`, `dossier_query`, `ioc_extract`, `email_headers` |
| `write` | changing a file | `create_directory`, `write_file`, `append_file`, `patch_lines`, `move_file`, `delete_file`, `refactor_rename`, `checkpoint_workspace`, `pdf_write`, `image_gen`, `cargo_fmt`, `commit_host_patch`, `remember`, `library_add`, `ach`, `decide`, `dossier_add`, `dossier_link` |
| `run` | running a command, a build, tests, or another agent | `shell`, `cargo_check`, `cargo_test`, `cargo_verify`, `delegate_task`, `swarm_orchestrate`, `escalate_blocker` |
| `network` | reaching the network | `web_fetch`, `docs_search`, `web_search`, `wayback_fetch`, `wayback_lookup`, `feed_read`, `watch`, `dns_lookup`, `tls_cert`, `http_headers`, `rdap_lookup`, `cert_history`, `host_profile`, `ioc_check`, `sanctions_check`, `contract_lookup`, `congress_search`, `govinfo_search`, `crs_search`, `attack_lookup`, `advisory_lookup`, `case_lookup`, `country_profile`, `datasheet_lookup`, `edgar_filing`, `flight_track`, `ship_track`, `sam_lookup` |

A tool from an MCP server is a write unless its server declares it read-only, and shares that
class's answers. An answer holds for the rest of the run and is never written to disk.

The gate rides on the session you are talking to. A subagent's own calls run under the launch you
approved when it was delegated, and anything with no one to ask goes as it did before. `shell` is
the one that asks every time, under a subagent too, with the command on screen.

## Startup

While the model, tools, and MCP servers are being built, the wordmark resolves out of static. It holds
for at least 2.2 seconds so it can be read, any key skips it once the agent is ready, and the welcome
card reports how long the agent actually took, which model is in use, and where its key came from.
The key is found on its own; the order is in [CONFIGURATION.md](CONFIGURATION.md).

With no key anywhere and no chat model on the machine yet, the first thing on the screen is a
question: which models to fetch. The four chat models are one choice, of which the smallest is
ticked and cannot be unticked, as it is what answers; ticking another fetches that one instead. The
vision model is ticked beside it, and the drawing model can be ticked as well. `↑` and `↓` move,
`space` ticks, `↵` fetches what is ticked, and `esc` leaves without fetching anything. The answer is
kept, so it is asked once, and how far each download has got is a row on the splash while it comes
down.

The card's provider line then reads `local · no API key found`: the session runs on the model on
this machine, and a note under the card says so. The card's tool line counts what the session's
model can actually call, not everything that is mounted. That model reads text only, so `/paste`
keeps nothing with a prompt on it; a picture saved in the workspace is read with `image_read`
instead, which fetches the vision model on its first call.

`/models` lists the six models this machine can run — the four chat models, the vision model that
reads pictures for them, and the one `image_gen` draws with — a line each, lit when the model is
here, saying how much came down when it is half fetched, and marking the chat model that answers.
`/models install <id>` puts one on: the download runs in the background, and the deck over the input
box says how far it has got. A model is kept only when every file of it is what its release pinned
it to, and one that was cut short goes on again from where it stopped. `/models use <id>` names the
chat model that answers; this session's server was started with the one it runs on, so the switch
takes effect at the next start. `/models remove <id>` takes one off. The chat model the session
runs on stays — start refinery with a key to take it off — and a model that was chosen comes back
without asking if it ever goes missing.

Outside a git repository, a note says that convoys, worktrees and the Refinery are off. The
`/convoy`, `/refinery`, `/worktrees`, `/swarm`, `/escalations` and `/proofpatch` commands answer that
they need a repository, and the tools behind them are not offered to the model.

A third note says that every tool asks before it runs, with the keys that answer and the command
that answers up front.

![The startup splash](../assets/splash.png)

### Opening in a state

`refinery <state>` opens the UI in a state — `swarm`, `wargame`, `build` or `design` — which
pre-runs that state's slash commands in the main tab once the UI is up: `/swarm`, `/wargame
<scenario>`, `/build [goal]` or `/design [question]`. `--model <id>` switches the session's model
first, `--dry-run` prints what would be pre-run and exits, and each state has flags of its own
(`refinery wargame --scenario strait --turns 3 --auto`). [docs/CLI.md](CLI.md) has every flag.

## Concurrent tabs (Workbench)

Independent interactive sessions run concurrently in one harness. Each tab owns its
conversation history, streaming/queued turns, prompt draft, token/USD accounting, and
verification scope; a turn in one tab does not block turns in another. Background-tab
completions are surfaced without stealing the active view, and cancelling a turn always uses
the scope of the tab that started it, even when other tabs have turns running. A subagent that
finishes leaves a line named by its role, `subagent #7 (cyber) done in 12.3s`, with a check
mark and the summary beside it.

With more than one tab open, the tabs stand on the rule at the top of the window, each
with its number and name: `▶` while a turn runs, a prompt is queued or a call waits in it for
your answer, `+3` once three turns have finished there since you looked, and `•` for an unsent
draft. The active tab is the bright one, on a piece of the
rule that is lit in the accent. On a terminal too small for the rule, the status line counts the tabs
instead (`2/3 tabs ▶`). When they do not all fit, the ones farthest from the active tab are
left out and an ellipsis stands for them.

A tab is named after the first prompt typed into it, so `Walk the permissions` is what the tab
is called from then on. One made with a name keeps it, and `/tabrename` changes it.

The commands go by vim's names, with its abbreviations and its counts. `2gt` is the second tab
from the start and `2gT` two tabs back; a count past the end lands on the last tab.

| Tab command | Alias / key | Purpose |
| :--- | :--- | :--- |
| `/tab new [title]` | `/tabnew`, `:tabe[dit]`, `:tabnew`, `Ctrl+T` | Create an independent tab (optionally titled) |
| `/tabnext [n]` | `/tabn[ext]`, `/tab next [n]`, `Ctrl+Tab`, `gt`, `2gt` | The next tab, or the `n`th from the start |
| `/tabprev [n]` | `/tabp[revious]`, `:tabN[ext]`, `/tab prev [n]`, `Ctrl+Shift+Tab`, `gT`, `2gT` | The previous tab, or `n` tabs back |
| `/tabfirst` · `/tablast` | `:tabfir[st]`, `:tabr[ewind]`, `:tabl[ast]`, `/tab first`, `/tab last` | The first tab, the last one |
| `/tab switch <id>` | `/tabselect <id>` | Switch to a tab by its session id |
| `/tab rename <title>` | `/tabrename <title>` | Rename the active tab |
| `/tabs` · `/tab list` | `:tabs`, `F2` palette | List tabs with running/queued/draft/unread state |
| `/tabpick` · `/tab pick` | `F4` | The tabs live: place in the strip, name, state, and what each holds and has spent. Opens on the tab whose call is waiting for you |
| `/tabjump` · `/tab jump` | `F5` | Switch to the tab whose call has waited longest |
| `/tabclose [id]` | `:tabc[lose] [id]`, `/tab close [id]` | Close an idle tab by id (defaults to active); refuses if it still owns turns, queued prompts, subagents or swarm jobs |

`Ctrl+Tab`, `Ctrl+Shift+Tab` and `Shift+Enter` share a byte with `Tab` and `Enter` on an old
terminal. refinery asks the terminal to send its keys apart (the kitty keyboard protocol, which
kitty, foot, Ghostty, WezTerm and recent Alacritty speak), and where that is refused they are
`Tab` and `Enter`; `gt`, `gT` and `Alt+Enter` work everywhere.

## `@` a file, `$ ` a command

`@` in the composer is for a file or a directory in the workspace. While it is being typed, a
list stands over the input box with what answers it: the entries of the last directory named,
directories before files, and for a bare word a file of that name from anywhere else in the
workspace. `↑` and `↓` choose, `Tab` puts the entry in the draft, and a directory keeps the list
open for what is in it. `Esc` closes it. Enter sends the prompt when the entry chosen is what
was typed already.

On send, every `@path` in the prompt goes to the model with what it points at: a text file up
to 64 KiB comes along whole, a directory as a listing of what is in it, and anything else as a
line saying why not (too large, binary, or not in the workspace). The transcript keeps the prompt
as it was typed.

A prompt that begins with `$ ` is a command of your own. It asks for nothing: it runs at the
root of the workspace, and what it printed stands in the transcript as a `shell` call, with
`Ctrl+C` to stop it. Text under the command line is a prompt: the command runs first and the
model reads its output with the question. A command on its own asks nothing of the model; it is
held and goes in front of the next prompt, so `what is in src?` after `$ ls src` is answered from
that listing. `$ ` on its own offers the commands entered in this session, newest first.

## An image from the clipboard

`/paste` reads the image in the system clipboard and keeps it with the draft. The deck over the
input box says so, `▣ image · 1100×496 png · goes with the next prompt`, and the prompt sent next
carries it to the model along with what was typed. An image with nothing typed is sent as it is,
and asks for itself. `/paste drop` puts it back, and a prompt carries six images at the most.

With the model on this machine, which reads text only, `/paste` says so and keeps nothing.

## Drawing an image

Ask for a picture and the model calls `image_gen`, which waits for your `y` like any other tool.
The prompt says what will draw it before anything is fetched or billed:
`a red fox in the snow, photograph · images/a-red-fox-in-the-snow.png · local sd-turbo · 512×512 ·
on this machine, nothing to pay`, or with an OpenAI key, `cloud gpt-image-1 · 1536×1024 · about
$0.016`. The first local image adds `the first image downloads 2.6 GB, once`; the screen then says
what is being fetched, and `drawing with sd-turbo on this machine: 512×512` while it runs. The
result is a record: the engine, the path, the price, the size and how long it took. The model is
told that it has not seen the image.

Prices, configuration and the engine's platform builds are in
[CONFIGURATION.md](CONFIGURATION.md).

## A game you referee

`/wargame <scenario>` starts a game in this tab — a stem under `wargames/` (`strait`, `grid`,
`berlin-1961`) or the path of a scenario file in the workspace. The card it commits names the
game, its sides, its turns and its cap, and says that starting the game is your approval to
spend. Each turn arrives as a table: a row a move, with its number, its side, its intent and its
argument, and its ruling beside it; a move still waiting says so, and a side that filed nothing
is named under the table. While a table waits, the next line you send is a ruling and not a
prompt — it goes to the game, and nothing reaches the model — and the status line under the
input box carries the hint: `awaiting your ruling (2 left): <n> ok|part|fail - reason`, one a
line. A line that is not a ruling is refused with the line named, and the game keeps waiting.

`/game auto` hands every table from here on to a white-cell leaf whose one ending tool is
`rule`; when it comes up short twice, `auto` stands down and the table is yours again, with the
reason on the line. `/game end` stops the sides, writes the log with the moves there are, and
runs no after-action — the line says all three. `/game log` shows the moves so far, a table a
turn, or the file the log went to once the game has ended. `/game export <file>` writes that
log to a path in the workspace. When a game plays out, the line it closes with says why it
stopped, what it played, what it spent, where the log went and how many of its indicators
became watches. [docs/WARGAMES.md](WARGAMES.md) has the whole of it.

## Three background jobs

`/redteam <file | text>` commits one line — the target, and where the report will go — and
starts four leaves in the background, one stance each. When they are done a card lands with the
report's path, `redteam/<slug>.md`, and the ranked claims, strongest first, five of them, one a
line. A stance that failed is named in the report, which is written whatever the others said.

`/decide <question>` commits its line and runs three leaves: `decide-draft` opens the decision
and names the options and the criteria, `decide-challenge` files the risks and the decision
points, and `decide-score` scores every option against every criterion with its reason. The
card carries the report's path, `decisions/<slug>.md`, and the ranking, one line an option,
highest first; an option nobody scored a pair for is named as unscored, and a leaf that failed
is named at the end.

`/audit [layer…] [question]` commits its card before the work starts: that it reads this
machine, that what it reads goes to the model on this tab so a local model keeps it here, which
layers the run starts at, and what it costs at most — two dollars in forty turns. The words
that name a layer are where the run starts, and the rest travel as its question. When the run
ends, the card is the report's path, `audits/<date>-<hostname>.md`, and its first lines.
[docs/HOST_AUDIT.md](HOST_AUDIT.md) is the page for what the audit reads and what it can never
show.

## The chain analysts

`/kill-chain [<question>|off]` and `/build-chain [<question>|off]` put a tab in session with one
analyst: the `kill_chain` specialist, which reads the sensor-to-effector loop as public doctrine
describes it, or the `build_chain` specialist, which reads the industrial loop that fields a
weapon. A bare command enters the session and commits a card — what the analyst reads, that its
answers stay in this tab's chat, that a question costs at most $1.50 and thirty turns, and that
`off` leaves it. A question asks at once.

From then on every plain line typed in that tab is the analyst's next question: the tab's own
model is not asked, and the answer lands in the same chat as the question. Each question is a
fresh run on the specialist's own tool pack, so it writes no file, and each carries the session's
last six exchanges, so a follow-up is asked in the light of what came before. A second question
asked while the first is still running is refused with a line saying so, and `/tasks` cancels a
run that will not end. `off` leaves the session, and the tab answers with its own model again.

`refinery kill-chain [question]` and `refinery build-chain [question]` open the UI with a tab of
the analyst's own already in session; [docs/CLI.md](CLI.md) has the flags.

## Modal Keybindings

| Mode / Key | Action |
| :--- | :--- |
| **`Insert` Mode** (default) | Steady bar cursor; type directly with Readline shortcuts (`Ctrl+A/E/U/K/W`) |
| `Esc` / `Ctrl+[` | Switch from `Insert`/`Command` → `Normal` mode; in `Normal`, cancel pending chord or active stream |
| `Alt+R` (or `:retry`) | Skip an active `429` / transient backoff sleep and retry immediately |
| `y` · `a` · `n` · `Esc` | While a tool call waits for your answer: allow it once, allow that tool for the rest of the run (`a`, never for `shell`), or refuse it. A key that follows other keys within 400 ms is not an answer. The tab keys still work; other keys wait |
| `Enter` | Submit prompt from `Insert` or `Normal` (queues prompt if a turn is streaming) |
| `Alt+Enter` / `Shift+Enter` / `Ctrl+J` | Insert newline in composer |
| `↑` · `↓` · `Tab` · `Esc` | While the list under `@` or `$ ` is open: choose an entry, put it in the draft, or close the list |
| `Ctrl+P` / `Ctrl+N` or `↑` / `↓` | Navigate prompt history (stashes unsent draft) or move across lines |
| **`Normal` Mode** (`Esc`) | Steady block cursor; supports numeric counts (`2dd`, `3w`, `5j`) |
| `h` `j` `k` `l` · `w` `b` `e` · `0` `^` `$` | Character, line, word, and line-boundary motions |
| `gg` / `G` · `%` · `f` `F` `t` `T` | Buffer start/end, matching bracket jump, and character find/till motions |
| `i` `I` `a` `A` `o` `O` | Enter `Insert` mode at cursor, line start/end, or open newline below/above |
| `dd` `dw` `d$` `D` · `cc` `cw` `C` `s` `S` | Linewise & motion-scoped delete / change operators (into yank register) |
| `x` `X` · `r<ch>` · `~` · `J` | Delete char, replace char, toggle case, or join lines |
| `yy` `Y` `yw` · `p` `P` | Yank lines/motions and paste after/before cursor |
| `u` / `Ctrl+R` | Multi-step undo / redo |
| `gt` · `gT` · `{count}gt` · `{count}gT` | Next tab, previous tab, the `n`th tab from the start, `n` tabs back |
| `:` | Enter **Ex Command Mode** (`:q`, `:w`, `:d`, `:help`, `:tools`, `:v`, `:model`, `:c`, `:clear`, `:tabn`) without losing an unsent draft |
| `ZZ` / `ZQ` · `Ctrl+C` | Submit-or-exit / quit immediately · Global interrupt (cancel stream, clear draft, or exit) |

## Slash & `:ex` Commands

| Command | Ex Alias | Description |
| :--- | :--- | :--- |
| `/help` (`/h`, `/?`) | `:h`, `:help` | Show commands and Vim/Readline keybindings |
| `/model [<id>]` | `:m`, `:model` | List the models this key can reach (`kimi`, `glm`, `cheap` on a compatible endpoint), or switch live |
| `/models [install\|use\|remove <id>]` | — | The models this machine can run: which are here, putting one on, naming the one that answers, taking one off |
| `/v [verbose\|full\|compact]` | `:v` | Cycle or set reasoning & tool output verbosity |
| `/tools` | `:tools`, `:ls` | List connected MCP servers (with counts) and all registered tools |
| `/permissions [allow\|ask\|block] [tool\|reads\|writes\|runs\|network\|all]`, `/permissions reset` | — | Which tools ask before they run, by class; answer up front for one tool or a whole class, for the rest of the run |
| `/paste [drop]` | — | An image from the system clipboard goes with the next prompt; `drop` puts it back |
| `/status` | — | Compare build/current Git revisions and source fingerprints; show whether restart is required |
| `/mcp [status]`, `/mcp on [server\|*]`, `/mcp off [server\|*]` | `:mcp` | List MCP servers, and turn them on or off once the active turns drain |
| `/s [raw]` (`/p`) | `:s`, `:history` | Inspect conversation history summary (`:s raw` for full `Debug` dump) |
| `/c` (`/compact`) | `:c`, `:compact` | Compact history to recent turns aligned cleanly to a user turn boundary |
| `/context` (`/tokens`) | — | Inspect context tokens, system prompt & tool schema costs, message distribution, tombstone/folded counts, largest contributors, and watermark limits |
| `/tab new [title]` · `/tabnext [n]` · `/tabprev [n]` · `/tab switch <id>` · `/tabs` · `/tabclose [id]` | `:tabe`, `:tabn`, `:tabp`, `:tabl` | Create, switch, list, and safely close concurrent tabs (see above) |
| `/clear` (`/reset`) | `:clear` | Clear conversation history (`:d` clears only the composer draft) |
| `/swarm` · `/convoy` · `/refinery` | — | Configure swarms, inspect/pause/resume per-Convoy supervisor, create/inspect/dispatch Convoys (`/convoy list`, `/convoy show <id>`), run the Refinery |
| `/escalations` · `/worktrees` | — | Review blockers and managed Git worktrees (`/worktrees prune` is Mayor-only) |
| `/tasks` (`:tasks`) | — | The delegated subagents: list them, as `running` or `queued`, and `cancel`, `steer`, `result` or `show` one |
| `/skills` | — | The skills installed, by source, and which of them are loaded ([docs/SKILLS.md](SKILLS.md)) |
| `/memory [forget <id>]` | — | The notes kept for later sessions, and where the file is; `forget <id>` removes one ([docs/MEMORY.md](MEMORY.md)) |
| `/sources [check <file>]` | — | What the tools fetched and kept, each with its number; `check <file>` reads a report's citations and quotations against them ([docs/ANALYSIS.md](ANALYSIS.md)) |
| `/watch [run [name]]` | — | The watches, when each is next due; `run` reads what is due now, or one watch by name, and shows what is new ([docs/ANALYSIS.md](ANALYSIS.md)) |
| `/ach [rate <matrix> <evidence> <hypothesis> <score> [note]]` | — | The latest competing-hypotheses matrix, drawn with the leader marked; `rate` overrides a rating ([docs/ANALYSIS.md](ANALYSIS.md)) |
| `/dossier <name>`, `/dossier export <file>.md [<name>]`, `/dossier remove <name> <[S#]>` | — | The neighbourhood of an entity, drawn in box characters; the dossier written out as Markdown with a Mermaid graph; an entity removed, only with its source's number ([docs/ANALYSIS.md](ANALYSIS.md)) |
| `/redteam <file \| text>` | — | A red team of a file of the workspace or of the text as given: four stances argue in the background, the report lands as a card with its path and its five highest-ranked claims ([docs/ANALYSIS.md](ANALYSIS.md)) |
| `/decide <question>` | — | A decision run in the background: a draft leaf, then a challenge and a score, the totals shown and `decisions/<slug>.md` written ([docs/ANALYSIS.md](ANALYSIS.md)) |
| `/audit [layer…] [question]` | — | The host audit, as a background job on the `blue_team` specialist; the report lands in `audits/<date>-<hostname>.md` ([docs/HOST_AUDIT.md](HOST_AUDIT.md)) |
| `/kill-chain [<question>\|off]` (`/killchain`) | — | This tab talks to the `kill_chain` analyst: every line typed here is its next question, and its answers stay in this chat; `off` leaves the session |
| `/build-chain [<question>\|off]` (`/buildchain`) | — | The same for the `build_chain` analyst, which reads the industrial loop that fields a weapon from the public record |
| `/wargame <scenario> [--turns <n>]` | — | Start a game in this tab, and you rule it; `<scenario>` is a stem under `wargames/` or a scenario file's path, and `--turns <n>` plays n turns instead of the scenario's own ([docs/WARGAMES.md](WARGAMES.md)) |
| `/game auto` · `/game end` · `/game log` · `/game export <file>` | — | Hand the tables to a white-cell leaf, end the game where it stands, show the moves so far, write the ended log to a workspace path ([docs/WARGAMES.md](WARGAMES.md)) |
| `/budget` (`/b`, `/limits`) | — | What this session may spend: the turn and session caps, and the spend against them |
| `/queue` | — | The prompts queued behind a streaming turn |
| `/verify [clippy] [filter]` | — | Run `cargo verify` (fmt + check + test) over the workspace now |
| `/build [<goal>\|off]` · `/design [<question>\|off]` | `:build`, `:design` | The mode this tab answers in: build makes the change and verifies it, design plans and changes nothing; `off` leaves the mode |
| `/usage` | — | What this run's model calls took, how each agent's tool calls ended, and what was refused |
| `/q` (`/quit`, `/exit`) | `:q`, `ZQ` | Exit the harness and print session token/cost summary |

## LLM request resilience

- **Structured `serde` Error Classification (`crates/base/src/llm_retry.rs`)**: Unwraps nested OpenRouter, OpenAI, Gemini, and Anthropic JSON error envelopes into actionable categories (`RateLimited` `429`, `ProviderOverloaded` `5xx`/`529`, `NetworkTransient`, `ContextLengthExceeded` `413`, `AuthInvalid` `401`/`403`, `InsufficientCredits` `402`) with `💡 tip:` remediation advice.
- **Automatic `429` Backoff Sleeps + Step Recovery (`agent/turn.rs`)**: Honors `Retry-After`, `X-RateLimit-Reset*` (epoch, seconds, `ms`, or compound `1m12.5s`), and inline `"retry in Xs"` hints with jittered exponential backoff (up to 6 retries for `429`, 4 for `5xx`/network). Renders a live animated countdown bar in the TUI (`Alt+R` or `:retry` to retry immediately; `Esc`/`Ctrl+C` to cancel) and resumes multi-turn tool chains from the last completed tool result without re-running finished edits.
- **Adaptive Burst Pacing & 90s Stream Watchdog**: Automatically smooths back-to-back request bursts after a `429` (`AdaptiveRatePacer`) and interrupts/retries silently stalled HTTP/SSE streams after 90 seconds of inactivity.
