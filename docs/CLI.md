# The command line

`refinery` with no command opens the terminal UI. Everything else on the command line is one of
three things:

- **a state** — `refinery swarm`, `refinery wargame`, `refinery build`, `refinery design`,
  `refinery kill-chain` and `refinery build-chain` open the UI in that state. A state is a short
  list of slash commands the session pre-runs once the UI is up, which is what `/swarm`,
  `/wargame`, `/build`, `/design`, `/kill-chain` and `/build-chain` do when they are typed.
- **a command that never opens the UI** — the headless JSON facade for swarms, the games a run
  kept, the memory file, ProofPatch, the benchmarks, Loop Lab, shell completions, and the two that
  say what this machine is set up to answer with (`doctor`) and get it there (`setup`).
- **help** — `--help` on anything, `refinery help <command>` for the same page, `--version`.

Every command, every flag and every value is described by `--help`; this page is the map.

## States

### What a state does

A state does not change what the harness is: the same tabs, tools, permissions and models are
there. It pre-runs its slash commands in the main tab as the UI comes up, in order, and whatever
they start — a turn, a game, a scheduler — is polled like anything else the session does. A
command that asks for a model or an MCP change stops the list there: the change is applied first,
and the commands after it run under the new model.

A chain state is the one that opens a tab: it pre-runs `/tabnew`, so the analyst's session is a tab
of its own, and the commands after it run there.

Two utilities are on every state:

| Flag | What it does |
| :--- | :--- |
| `--model <MODEL>` | Switches the session's model as the UI opens, as `/model <id>` does. It runs before the state's own command. |
| `--dry-run` | Prints the slash commands the state would pre-run, one a line, and exits without opening the UI. |

`--dry-run` is the way to see exactly what a state will do:

```bash
$ refinery build --clippy --model kimi 'add clap to the CLI' --dry-run
/model kimi
/verify clippy
/build add clap to the CLI
```

### `refinery swarm`

Opens the UI in the swarm state. With no flag it pre-runs `/swarm`, which shows the swarm
configuration. Each flag pre-runs the `/swarm` command that does the same thing; only one action
may be given. `--run` and `--headless` pre-run nothing — they never open the UI, and each has
its own section below.

| Flag | Pre-runs |
| :--- | :--- |
| `--start <CONVOY_ID>` | `/swarm start <id>` |
| `--pause <CONVOY_ID>` | `/swarm pause <id>` |
| `--resume <CONVOY_ID>` | `/swarm resume <id>` |
| `--scheduler [<CONVOY_ID>]` | `/swarm scheduler [<id>]` — the scheduler's status, for one convoy or all |
| `--mode <mayor\|standard>` | `/swarm mode <mode>` |
| `--depth <1..8>` | `/swarm depth <n>` — how deep a swarm may delegate |
| `--witness <on\|off>` | `/swarm witness <on\|off>` |
| `--auto-worktree <on\|off>` | `/swarm auto-worktree <on\|off>` |
| `--auto-refinery <on\|off>` | `/swarm auto-refinery <on\|off>` |
| `--local-orchestration <on\|off>` | `/swarm local-orchestration <on\|off>` |
| `--run <CONVOY_ID>` | Nothing: one unattended run to completion, then a JSON report (below) |
| `--timeout <SECONDS>` | Nothing: how long `--run` waits, over what the configuration says |
| `--allow-shell <PATTERN>` | Nothing: one more shell command pattern `--run` may execute, for every role. Repeatable |
| `--headless [<PAYLOAD>]` | Nothing: the headless JSON facade runs instead of the UI (below) |

Outside a git repository the swarm commands say so and the tools behind them are not offered.

### `refinery wargame`

Opens the UI in the wargame state and pre-runs `/wargame <scenario>`, which reads the scenario,
checks that every model the game will run calls the harness's tool before the first turn, and
starts the game in the tab with you as its referee. Without `--scenario` it pre-runs `/wargame`
alone, which says what the command takes.

| Flag | What it does |
| :--- | :--- |
| `--scenario <SCENARIO>` | The game to play: a stem under `wargames/` — `strait`, `grid`, `berlin-1961` — or a scenario file's path in the workspace. |
| `--turns <1..30>` | Plays this many turns instead of the scenario's own. Pre-runs `/wargame <scenario> --turns <n>`. |
| `--auto` | Hands the table to a white cell as the game starts, as `/game auto` does. |
| `--list` · `--show <ID\|SLUG>` · `--export <ID\|SLUG> <FILE>` | Read the games a run kept instead of opening the UI (below). |

```bash
refinery wargame --scenario strait --turns 3 --auto
```

The game's cap, its sides' models and its watch interval come from the configuration and the
scenario, not from the command line; [WARGAMES.md](WARGAMES.md) has the whole of it.

### `refinery build`

Opens the UI in the build state and pre-runs `/build [goal]`. Build mode is one paragraph in
front of every prompt the tab sends: make the change in the workspace, then verify it with the
project's own checks, and say what was changed, what was run and what is still unverified.

| Argument or flag | What it does |
| :--- | :--- |
| `[GOAL]` | What to build. With it the first turn starts as the UI opens, under the mode. |
| `--verify` | Runs the workspace's checks as the session opens, as `/verify` does. |
| `--clippy` | The same checks with clippy's lints, as `/verify clippy` does. |

The checks run before the goal, so the first turn starts from what they say about the workspace.
`--verify` and `--clippy` are one or the other.

### `refinery design`

Opens the UI in the design state and pre-runs `/design [question]`. Design mode is the same kind
of paragraph, asking for the opposite: the steps in order, the files each step touches, the
risks, and how each step is checked — and no edit, no command that changes the workspace, and no
edit handed to a subagent.

| Argument or flag | What it does |
| :--- | :--- |
| `[QUESTION]` | What to design. With it the first turn starts as the UI opens, under the mode. |
| `--decide` | Weighs the question in the background as well, as `/decide <question>` does. |

### `refinery kill-chain` and `refinery build-chain`

Each opens the UI with a tab of the analyst's own and puts that tab in the analyst's session:
`/tabnew kill chain` then `/kill-chain [question]`, or `/tabnew build chain` then
`/build-chain [question]`. From then on every line typed in that tab is the analyst's next
question, and its answer lands in the same tab's chat. No report is written to a file.

| Argument | What it does |
| :--- | :--- |
| `[QUESTION]` | The first question to ask. With it the first run starts as the UI opens; without it the tab enters the session and waits. |

`--model` switches the model the analyst answers on, before its tab is opened: a run uses the
tab's model, not the swarm's lead model.

```bash
refinery kill-chain --model kimi 'how long does a find-fix-track loop take?'
refinery build-chain --dry-run
```

The kill-chain analyst reads the sensor-to-effector loop as public doctrine describes it, and the
build-chain analyst the industrial loop that fields a weapon. Both are the `kill_chain` and
`build_chain` specialists from the one specialist list, each on its own tool pack, and both are
read-only: they write no file and plan no real operation.

### The chain analysts in the UI

`/kill-chain [<question>|off]` and `/build-chain [<question>|off]` enter and leave the same
sessions by hand, in the tab that asks. A bare command enters the session and commits a card that
says what the analyst reads, what a question costs and how to leave; a question asks at once;
`off` leaves it, and the tab answers with its own model again. A session belongs to its tab, and
one tab talks to one analyst.

Each question is a fresh run that carries the session's last six exchanges, so a follow-up is
asked in the light of what came before. A question costs at most $1.50 and thirty turns; a second
question asked while the first is still running is refused with a line saying so, and `/tasks`
cancels a run that will not end.

### Modes in the UI

`/build [<goal>|off]` and `/design [<question>|off]` set and leave the same modes by hand, in the
tab that asks. A mode lasts until `off`, and it belongs to its tab: a new tab answers plainly. A
mode is not a permission — every tool still asks before it runs, and the model's own refusals are
the model's.

## Commands that never open the UI

### The headless JSON facade: `refinery swarm --headless`, `refinery headless`

One JSON object in, one JSON value out, for automation and CI. It takes the payload as an
argument or `-` for stdin:

```bash
refinery swarm --headless '{"action": "list"}'
refinery headless '{"action": "health"}'
cat request.json | refinery swarm --headless -
```

Everything after `--headless` is the payload, so `refinery swarm --headless --help` prints the
facade's own page. [SWARM.md](SWARM.md) has the actions it allows and the ones it refuses, and
the output contract.

### An unattended run: `refinery swarm --run <CONVOY_ID>`

The facade above answers a question about durable state and exits, so it cannot drive a Convoy:
the workers it would start do not survive the process. This is the other half. It keeps the
process alive for as long as the Convoy can still move and prints one JSON report saying how the
run ended. The Convoy engine advances itself — a worker that finishes drives the next wave and
the Refinery from inside its own task — so a run only starts the scheduler, waits, and reports.

```bash
refinery swarm --run convoy-1
refinery swarm --run convoy-1 --timeout 900
refinery swarm --run convoy-1 --allow-shell 'cargo test*' --allow-shell 'git status'
```

Starting a run **resumes** the Convoy: an operator who paused it asked the loop to stop, and
`--run` is an explicit request to start it again. It clears the durable pause flag exactly as
`/swarm resume <id>` does.

| Flag | What it does |
| :--- | :--- |
| `--run <CONVOY_ID>` | The Convoy to run. A Convoy that does not exist is an error. |
| `--timeout <SECONDS>` | How long to wait before reporting `timeout`, from 1 to 86400. Overrides `[swarm.run] timeout_secs`; without either it is 3600. |
| `--allow-shell <PATTERN>` | One more shell command pattern this run may execute, for every role. Repeatable, and added to the configuration's grants. |

Both `--timeout` and `--allow-shell` require `--run`, and `--run` cannot be combined with
`--dry-run` or any other action.

The report is one JSON object on stdout:

| Field | What it holds |
| :--- | :--- |
| `convoy_id` | The Convoy that was run. |
| `status` | How it ended — the table below. |
| `tasks` | One object per task: `id`, `role`, `status`, and `branch`, `commit_sha` and `artifact_summary` where the task has them. |
| `unresolved_escalations` | How many escalations are still unresolved, across every Convoy. |
| `start_report` | What starting the scheduler said: the Refinery batch it ran and the wave it dispatched. |
| `elapsed_secs`, `timeout_secs` | How long the run waited, and how long it was allowed to. |

`status` is `completed` and nothing else means every task landed:

| Status | What it means |
| :--- | :--- |
| `completed` | Every task completed. Exit code `0`. |
| `failed` | A task failed. |
| `escalated` | A task escalated and waits for an operator. |
| `awaiting_landing_approval` | A branch is ready and its contract asks a person to approve landing. |
| `awaiting_refinery` | A branch is ready and the automatic Refinery will not take it. |
| `blocked` | A task never ran, because its dependencies did not complete. |
| `timeout` | Time ran out while something could still move. |

Every other status exits `1`, and the report is printed either way.

A run answers nobody, so three limits are worth knowing before it is used:

- **No escalation can be resolved.** A task that escalates ends the run as `escalated`; resolve it with `/escalations resolve` and run again.
- **No landing can be approved.** A task whose contract sets `manual_landing` ends the run as `awaiting_landing_approval`; `/refinery <id>` lands it.
- **No MCP server is started under the default configuration.** `[mcp] lazy` defaults to `true`, so nothing is spawned at launch, and a run has no `/mcp on` to spawn it: a worker reaches native tools only. Set `[mcp] lazy = false` and the run connects the configured servers at boot, exactly as the UI does.

Nobody can approve a shell command in a run, so one is refused before the approval broker is
reached unless a grant names it. Grants come from `[[swarm.run.shell]]` in the configuration and
from every `--allow-shell`; a grant may name one role or every role. A pattern matches the whole
command, with `*` for any run of characters and `?` for exactly one. A command carrying `;`, `&`,
`|`, a backtick, `$(`, `>`, `<` or a newline is refused whatever the grants say, because the tool
runs it through `/bin/sh -c` and a grant names one command.

### The games a run kept: `refinery wargame --list|--show|--export`

```bash
refinery wargame --list                        # the games in the file, latest first
refinery wargame --show <id|slug>              # one game's log, as Markdown
refinery wargame --export <id|slug> <file>     # the same log, written to a file
```

They read the memory file of the workspace the command is called from.

### `refinery memory`

The notes, the ledger and the sources in the same file, from a shell: `stats`, `search <words>`,
`list [N]`, `forget <id>`, `sources [N]`, `watch [run [name]]`, `check <file>`.
[MEMORY.md](MEMORY.md) has each of them.

### `refinery proofpatch`

ProofPatch: compile a bounded change contract and gather its evidence.
[PROOFPATCH.md](PROOFPATCH.md).

### `refinery bench`

Times the harness's own hot paths against the current workspace, with no model, no network and
no credentials: `--json`, `--quick`. [BENCHMARKS.md](BENCHMARKS.md).

### `refinery lab` and `refinery lab-agent`

Loop Lab: `lab run <suite> --candidate <candidate>` and `lab compare <baseline> <candidate>`;
`lab-agent` reads one request on stdin and writes one JSON answer.
[LOOP_LAB.md](LOOP_LAB.md).

### `refinery completions <shell>`

Prints a completion script for `bash`, `zsh`, `fish`, `elvish` or `powershell`:

```bash
refinery completions zsh > ~/.zfunc/_refinery
```

The script is built in memory and written once, so piping it into `head` is safe.

### `refinery doctor`

Prints what this machine is set up to answer with, and what is missing: the provider and where its
key came from, every place a key is looked for in the order a session reads them, the models and
the engine on this machine, and the one thing to do next. It calls no provider, so a key that is
here and wrong looks exactly like one that works, and the report says so. It exits `1` when nothing
could answer. `--fetch` brings what is missing for a session on this machine — the engine that
serves the models, and the chat model that answers — and `--fetch --all` every model there is; each
file is checked against the checksum pinned for it, and what to do next is said again once they
are here.

### `refinery setup`

Gets this machine from nothing to answering. With no flags and a terminal it asks which: paste an
API key, or fetch the model that answers when there is no key. `--key <KEY>` and `--key-stdin` save
a key in your configuration file, where only you can read it — `--key-stdin` keeps it out of your
shell history and out of `ps`; `--base-url <URL>` and `--provider <openai|anthropic|compatible>`
go with a key; `--local` fetches the engine and the chat model that answers, and `--all` every model
there is.
A key typed in a session with `/setup` is saved the same way, and answers from the next start.

## Help

| What | What it prints |
| :--- | :--- |
| `refinery --help` | The front page: every command, and the long description of what a state is. |
| `refinery help <command>` | The same page as `<command> --help`. |
| `refinery <command> --help` | That command's arguments, flags and values, each with a sentence. |
| `refinery <command> -h` | The short form of the same page. |
| `refinery --version` | The version. |

The commands that keep the parser they had — `headless`, `memory`, `proofpatch`, `bench`, `lab` —
answer `--help` in their own words, as they always did.

## Exit codes

| Code | What it means |
| :--- | :--- |
| `0` | The command did what it was asked. |
| `1` | The command ran and failed, or the UI could not start. |
| `2` | The command line was not understood: an unknown command, a flag that does not exist, two actions at once, a value out of range. |

`--dry-run` exits `0` after printing what it would have pre-run. `refinery doctor` exits `1` when
nothing on this machine could answer, and `refinery setup` when it could not save the key or fetch
the model.

## What moved

`swarm` and `wargame` were commands that never opened the UI; they are states now, and their old
work is under flags.

| Before | Now |
| :--- | :--- |
| `refinery swarm '<json>'` | `refinery swarm --headless '<json>'`, or `refinery headless '<json>'` |
| `refinery swarm -` | `refinery swarm --headless -` |
| `refinery wargame list` | `refinery wargame --list` |
| `refinery wargame show <id\|slug>` | `refinery wargame --show <id\|slug>` |
| `refinery wargame export <id\|slug> <file>` | `refinery wargame --export <id\|slug> <file>` |

Every other command is spelled as it was.
