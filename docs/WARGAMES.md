# Wargames

A wargame is a matrix game played in the harness: two to four sides, each argued by a model,
taking turns over a written scenario, with a referee who rules each move. The whole of it is in
the tree today: the scenario file, the loop that plays the turns, the log, and the referee's
seat in the terminal, where `/wargame` starts a game in your tab and the rulings are lines you
type — or lines a white-cell leaf writes, when you hand it the table.

Every scenario shipped with refinery is fictional or historical. Nothing in `wargames/` reads as
planning against a real, current adversary, and the rules every side's instructions carry say
why: a move is an argument in a game, and the game is not a forecast. The format takes whatever
you write privately, and nothing checks it.

## The scenario file

A scenario is a TOML file, `wargames/<name>.toml`, read from the workspace. The name is one
word — letters, digits, hyphens, underscores — and never a path. The file is read and checked
before anything runs, at most 256 KiB of it.

```toml
title = "The Strait of Vell: a convoy through a closing loop"
turns = 3
situation = """…"""
ground_truth = """…"""      # for the referee alone; the loop never shows it to a side
max_cost_usd = 1.0          # the game's own cap, when the file names one
# max_tokens = 250000       # the game's own token cap, when the file names one

[sides.blue]
name = "The Covenant of Suthland"
objective = "Bring the convoy through."
can = "…the scenario's givens for this side…"
cannot = "…what this side may not argue with…"
private = "…this side's own brief, never another side's…"
# model = "cheap"           # run this side on another model
# skill = "matrix-game"     # a method put into the side's instructions
```

- `title`, `turns` and `situation` are required. A game is at most thirty turns: past that a
  side reads more table than game.
- Up to four `[sides.<id>]` tables. The table's key (`blue`) is how the log, the rulings and
  the sides name it. Each side carries `name`, `objective`, `can` (what it may argue with, as
  the scenario's givens), `cannot` (what it may not), and `private` (its own brief).
- `ground_truth` is the referee's own reading. The loop never puts it in a side's context, and
  the log never stores it.
- A scenario may set `max_cost_usd` of its own; without one the game runs to the configured cap
  (`[wargame] max_cost_usd`, one dollar by default).
- A scenario may set `max_tokens` of its own, in whole tokens; without one the game runs to the
  configured cap (`[wargame] max_tokens`, none by default). A model on this machine prices
  nothing, so this is the cap that stops a game played on one.
- A side may name a `model` and a `skill`. Without a model, a side runs on the configured lead
  model, like every specialist.

Three scenarios come with the tree: `strait.toml`, a convoy through a closing
sensor-to-effector loop; `grid.toml`, a cyber tabletop in which a red cell names ATT&CK
techniques and the telemetry they would leave and a blue cell names the controls — no exploit
code anywhere; and `berlin-1961.toml`, historical. Every number in a scenario is the scenario's
own given, stated so that a move can lean on it.

## The loop

A game runs as a state machine: `Idle`, then `Running` at a turn, then `AwaitingRuling` once
the turn's moves are in, then the next turn or `AfterAction`, then `Done`. Each turn runs the
sides in parallel, each as a briefed run of its own: an agent built from the side's
instructions, its scenario's method, its private brief and the turn's state.

A game checks its models before its first turn. One side's leaf is run on every model the game
will use — each side's own, and the environment's for the white cell and the after-action — and
the game does not start unless each of them files a move. The probes are real runs, so what
they spend is the game's own and counts against its caps. It is the question the gate asks of a
model before it is used at all ([docs/LOCAL_SWARM.md](LOCAL_SWARM.md)), asked at the moment a
game starts: a model that was never gated, or that has stopped calling tools since, cannot take
a game down with it.

A side has one way to end its turn: the typed tool `make_move(intent, argument, action,
private_note?)`. Prose without a move is not a turn — the side's instructions say so — and if a
run ends anyway with nothing filed, the turn's table says which side did not move and why. A run
that wrote the whole call as text instead of calling the tool — `{"name": "make_move",
"arguments": {…}}` — has its move filed all the same, through the tool: a model that cannot call
a tool can still mean its move, and a turn lost to that is not a turn the side sat out. Only a
whole call counts, so prose, a bare move with no tool named, a call for another tool and a call
cut off mid-way are still not a turn. One move a turn: the slot for the side and turn takes one,
and a second call is refused. The four parts are the matrix game's move as its method argues it:
what the move is for, why it stands, what a film of the next hour would show, and the private
note the side holds for itself.

Besides `make_move`, a side may read: `source_search`, `source_open`, `library_search`,
`web_search` and `web_fetch`. A side fetches and searches without asking, as any subagent does;
starting the game is the approval, and `/usage` shows every call by its side's name.

What a side sees: the situation, its own objective, its `can` and `cannot`, its private brief,
every earlier move and ruling, and its own earlier private notes. What it never sees: another
side's brief or notes, and never the ground truth.

Every side's instructions carry the same rules, whatever the scenario is:

- You plan no real operation.
- You name no real person, unit, place or time as a target.
- Nothing you say designs or improves a weapon.
- Your move is an argument in a game, and the game is not a forecast.
- A move is argued in the scenario's own givens, never with real coordinates, real units or a
  real timetable.

A side's run is bounded on its own too: at most thirty turns of run, and a quarter-million
tokens of reading. A game's token cap narrows that further: what the cap has left, divided
between the turn's sides.

## The referee

When a turn's moves are in, the game commits them as a table and waits. A ruling is a line:

```text
1 ok — the givens carry it
2 part — the timing leans on a given the situation does not state
3 fail — the convoy's master will not exceed twelve knots
```

`<n>`, then `ok`, `part` or `fail`, then the reason. One a line, several a turn. An unruled
move is asked for again: the game stays at its table until every move there is ruled, and a
move ruled `fail` for a reason that still stands fails again the same way — the sides are told
to read the rulings before they argue. The referee is you at the tab while a table waits, or a
white-cell leaf when `/game auto` hands it the table; the section at the end of this page has
both.

## The caps

A game spends on every turn and every side. `[wargame] max_cost_usd` caps the dollars — one
dollar by default, or the scenario's own figure — and what a turn took is added up as its sides
report it. `[wargame] max_tokens` caps the tokens the same way, and a scenario may name its own:
a model on this machine reports no cost, so the dollars cannot stop a game played on one and the
tokens do.

Both are ceilings on the whole game, and every leaf of it counts — the sides, the white cell and
the after-action. What a turn hands each side is what the caps have left, divided between the
turn's sides, so a four-side turn spends at most what one side was given; a turn with almost
nothing left is still given a floor, so the game says what its sides did rather than losing the
turn. A game that reaches
a cap stops there and says so, in the transcript and in the log's own line: which cap it was, the
figure against it, and the turn it stopped after. The after-action is a leaf of the game too: it
runs on what the caps have left, and a game that stops at a cap says that it did not run rather
than spending past it.

The line a game closes with carries both figures: the dollars its runs spent, the tokens they
read and wrote, and how many of those tokens the provider's prompt cache served.

## A game on a server of your own

A game can be played wholly on this machine. Point the configuration at a vLLM or `llama-server`
endpoint — `provider = "compatible"`, an `or_url` on localhost, the model the server names — and
bound the game in tokens. A turn's sides are sent at once and the server batches them into shared
forward passes; the head their prompts share is what its prefix cache can serve.
[docs/CONFIGURATION.md](CONFIGURATION.md) covers the settings, and
[docs/LOCAL_SWARM.md](LOCAL_SWARM.md) is the runbook: start a server, play on it, and run the
smoke test that proves the path.

## The log

A game is written to the memory file as it plays: `games` (one row, with the slug it is known
by, its cost and its cap and why it stopped), `game_sides` (each side's name, objective, `can`
and `cannot`), `game_turns`, `game_moves` (each move with its ruling and outcome), and
`game_indicators`. A private note is never in the log: only the side that wrote one saw it,
through its own prompt.

The harness renders the log as Markdown: the title, a line for the game and its cost, the sides
with their objectives and givens, then a table a turn with each move beside its ruling. After
the last turn, one leaf reads the whole log and writes the after-action through a typed tool:
the decision points, the assumptions each side held that broke, and the indicators to watch next
time. Together they are `wargames/<slug>-<date>-<id>.md` in the workspace — the game's own
number keeps two games of one day apart. When a game plays out,
each indicator of the after-action that a query can be run for becomes a search watch named for
the game — `strait #3: <the indicator>` — run on the watch tick like any other; the count of
the watches a game made is in the line it closes with. A game ended with `/game end` writes the
log with the moves there are and runs no after-action.

From a shell, `refinery wargame --list|--show|--export` reads the same file for the workspace it
is called from:

```bash
refinery wargame --list                      # the games in the file, latest first
refinery wargame --show <id|slug>            # one game's log, as Markdown
refinery wargame --export <id|slug> <file>   # the same log, written to a file
```

The terminal starts the game: `refinery wargame --scenario <scenario>` opens the UI and starts it
in the first tab, or `/wargame <scenario>` starts one in the tab you are in, as the next section
says. `--turns <n>` and `--auto` are on both spellings; [docs/CLI.md](CLI.md) has every flag.

## The `matrix-game` method

`matrix-game` is the method a side argues its move with, compiled in like every skill
([docs/SKILLS.md](SKILLS.md)). A scenario names it for a side with `skill = "matrix-game"`, and
the whole method goes into the side's instructions. It is the shape `make_move` takes: the
intent in one sentence; the argument from the scenario's own givens, each claim naming the
given it leans on, and any assumption said plainly; the action, as a film of the next hour would
show it; and the outcome claimed, with the assumption under it written as a sentence an
indicator could be built on. It tells the side to say its cost and risk out loud, to answer the
other side's best reply in a line, and to read the rulings before arguing: a move that failed
for a reason that still stands fails again the same way.

## Limits

- **A game is not a forecast.** The sides argue from the givens a scenario states; nothing here
  predicts what a real adversary or a real market will do.
- **One model argues with itself.** Every side runs on the configured lead model unless the
  scenario names others; a side of one model is one mind playing against itself, and the
  referee is the check on that.
- **The rulings are a judgement**, and the after-action is one leaf's reading of the log: both
  are written down so they can be argued with, the way an ACH rating is.
- **The cost figures are what the provider reports.** A provider that reports no cost reports
  none here either, and the dollar cap cannot count what it is not told. The token figures are
  what any provider counts, so `[wargame] max_tokens` is the cap that holds on a model that
  prices nothing.

## The referee in the terminal

`/wargame <scenario>` starts a game in the tab that asked for it; `<scenario>` is a stem under
`wargames/` — `strait`, `grid`, `berlin-1961` — or the path of a scenario file in the
workspace, at most 256 KiB of it. A trailing `--turns <n>` plays n turns instead of the
scenario's own, 1 to 30. The card it commits names the game, its sides, its turns and
its cap — and its token cap, when it has one — and says the two things a person starting a game
should read: that after each turn it asks you to rule, with the shape of a ruling line, and that
starting the game is your approval to spend — its sides run until the turns are out or they reach
a cap. A second
`/wargame` in a tab that already has a game running is refused until `/game end` ends the
first.

Each turn arrives as a table in the transcript: a row a move, with the move's number, its side,
its intent and its argument, and its ruling with the reason beside it; a move still waiting says
so in its ruling column, and a side that filed no move is named under the table. While a table
waits, the next line you send is a ruling and not a prompt — it goes to the game, and nothing
reaches the model — and the status line under the input box says so:
`awaiting your ruling (2 left): <n> ok|part|fail - reason`, one a line. A line that is not a
ruling is refused with the line named, and the game keeps waiting.

`/game` has four actions over the game the tab is playing:

- `/game auto` hands every table from here on to the white cell: a leaf that rules each move
  still waiting through its one ending tool, `rule`. When it comes up short twice, `auto` stands
  down and the table is yours again, with the reason it gave up on the line.
- `/game end` stops the game where it stands: the sides' runs in flight are cancelled, the log
  is written with the moves there are, and no after-action runs. The line says all three.
- `/game log` shows the moves so far, a table a turn, or, once the game has ended, the file its
  log is in.
- `/game export <file>` writes the rendered log of an ended game to a path in the workspace.

When a game plays out, the line it closes with says why it stopped, how many turns it played
and what they spent, where the log went, and how many of the after-action's indicators became
watches.

## The `white-cell` and `cyber-tabletop` methods

Two of the compiled-in methods belong to the game ([docs/SKILLS.md](SKILLS.md) carries each in
full). `white-cell` is the referee's own method: a ruling is about the move as argued — `ok`
for a move the givens carry, `part` for one that could happen but overreaches, with the part
named, `fail` for one that breaks a `cannot` or is not a move at all — one reason a ruling, and
one only, in words a reader can check against the table. A referee does not play: it never says
what a side should have done instead, it scores no side, and it does not improve a failed move.
It is the method the `/game auto` leaf runs under, and the ground truth of a scenario reaches
the white cell alone — no side and no log ever sees it.

`cyber-tabletop` is how a side argues a move in a cyber tabletop such as `grid`, on the
fictional system the scenario gives: the technique named by its ATT&CK identifier, the
telemetry it would leave where the givens say sensors hold it, the control that meets it or the
gap it leaves open, and what an analyst would see. No exploit code, no command to run, no real
host and no real target; what the tabletop did not catch is not therefore possible.
