# Wargames

A wargame is a matrix game played in the harness: two to four sides, each argued by a model,
taking turns over a written scenario, with a referee who rules each move. The scenario file, the
loop that plays the turns, and the log are in the tree today; the step that puts the referee in
front of you in the terminal is the one still being built, and the page ends with it.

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

[sides.blue]
name = "The Covenant of Suthland"
objective = "Bring the convoy through."
can = "…the scenario's givens for this side…"
cannot = "…what this side may not argue with…"
private = "…this side's own brief, never another side's…"
# model = "cheap"           # run this side on another model
# skill = "matrix-game"     # a method put into the side's instructions
```

- `title`, `turns` and `situation` are required. A game is at most twelve turns: one longer is
  a campaign, not a game.
- Up to four `[sides.<id>]` tables. The table's key (`blue`) is how the log, the rulings and
  the sides name it. Each side carries `name`, `objective`, `can` (what it may argue with, as
  the scenario's givens), `cannot` (what it may not), and `private` (its own brief).
- `ground_truth` is the referee's own reading. The loop never puts it in a side's context, and
  the log never stores it.
- A scenario may set `max_cost_usd` of its own; without one the game runs to the configured cap
  (`[wargame] max_cost_usd`, one dollar by default).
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

A side has one way to end its turn: the typed tool `make_move(intent, argument, action,
private_note?)`. Prose without a move is not a turn — the side's instructions say so — and if a
run ends anyway with nothing filed, the turn's table says which side did not move and why. One
move a turn: the slot for the side and turn takes one, and a second call is refused. The four
parts are the matrix game's move as its method argues it: what the move is for, why it stands,
what a film of the next hour would show, and the private note the side holds for itself.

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
tokens of reading.

## The referee

The referee is a person. When a turn's moves are in, the game commits them as a table and
waits. A ruling is a line:

```text
1 ok — the givens carry it
2 part — the timing leans on a given the situation does not state
3 fail — the convoy's master will not exceed twelve knots
```

`<n>`, then `ok`, `part` or `fail`, then the reason. One a line, several a turn. An unruled
move is asked for again: the game stays at its table until every move there is ruled, and a
move ruled `fail` for a reason that still stands fails again the same way — the sides are told
to read the rulings before they argue.

## The cost cap

A game spends on every turn and every side. `[wargame] max_cost_usd` caps it — one dollar by
default, or the scenario's own figure — and what a turn took is added up as its sides report it.
A game that reaches the cap stops there and says so, in the transcript and in the log's own
line: the recorded cost against the cap, and the turn it stopped after.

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
time. Together they are `wargames/<slug>-<date>.md` in the workspace.

From a shell, `refinery wargame` reads the same file for the workspace it is called from:

```bash
refinery wargame list                  # the games in the file, latest first
refinery wargame show <id|slug>        # one game's log, as Markdown
refinery wargame export <id|slug> <file>   # the same log, written to a file
```

Starting a game is the terminal's to do, and that step is being built; a game a shell can see
has already been played.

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
  none here either, and the cap cannot count what it is not told.

## The referee in the terminal

The referee today is a person with no seat in the terminal: the loop, the rulings and the log
are built, and the step that hands you the table and takes your ruling lines is the next one,
being written now. When it lands it gets its own section here.
