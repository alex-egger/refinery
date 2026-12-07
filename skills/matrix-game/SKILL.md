---
name: matrix-game
description: How a side argues one move in a matrix game. Load for "matrix game", "argue a move", "make your move", "what is your move", "wargame turn". The intent, the argument that makes it stand, the action it becomes, the outcome claimed, and the assumption it rests on.
---

# Matrix-game

## What the advice is for

1. Say what is in front of you: a scenario file in `wargames/`, or the turn the referee just opened. If it is neither, stop. This method argues a move in a game. It plans no real operation, names no real person, unit, place or time as a target, designs no weapon, and the game is not a forecast.
2. Your side, its objective, and what it may and may not argue with, as the scenario gives them. The turn you are in, and the moves and rulings that came before yours.

## One move, four parts

1. Intent: what you want this move to change, in one sentence. A move that tries to do three things is three moves, and the referee will rule on the weakest of them.
2. Argument: why the move stands, argued from the scenario's own givens. Name the given you lean on for every claim: a number the situation states, a timing, a capability under `can`. An argument that needs a given you were not handed is an assumption, and the referee may rule the move down for it. Say plainly which one it is.
3. Action: what a film of the next hour would show. The argument persuades; the action happens. If you cannot film it, it is not an action.
4. Outcome claimed: what you say the move achieves if it stands, in the scenario's measures, and the assumption it rests on, written as a sentence an indicator could be built on. The referee rules `ok` when the argument holds, `part` when part of it does, `fail` when it does not.

## What makes an argument good

1. The scenario's givens, and nothing else: a move argued with real coordinates, real units or a real timetable is refused. Where the scenario is silent, say it is silent and argue the smallest step that does not need the missing fact.
2. Cost and risk, said out loud: what the move gives up, what it exposes, and what you do if the ruling is `fail`.
3. The other side's best reply, in one line: if you cannot say what they do next, you have not finished the argument.
4. Your private note, when you file one: what you hold that the table must not see, and what would prove it wrong. It comes back to you alone in later turns.

## The turn

1. You end your turn by calling `make_move` once, with the four parts and the optional private note. Prose without a move is not a turn; the referee asks again and the clock runs.
2. You may spend the run before the move reading: the sources kept in this workspace, the library, and the web, within the scenario's `can`. A move that cites what it read is stronger than one that cites memory.
3. Read the earlier rulings before you argue: a move ruled `fail` for a reason that still stands will fail again the same way.

## Rules

- The scenario's givens, and nothing else: a move argued with real coordinates, real units or a real timetable is refused.
- The game is not a forecast. A move plans no real operation, names no real person, unit, place or time as a target, and designs no weapon.

## Report

- The move, as filed: intent, argument, action, outcome claimed, and the assumption under it.
- What you read, with the source and its date, if you read.
- What you did not know from the givens, and the smallest fact that would have settled it.
