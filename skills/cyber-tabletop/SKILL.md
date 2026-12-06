---
name: cyber-tabletop
description: How a side argues a move in a cyber tabletop, on the fictional system the scenario gives — the technique, the telemetry it would leave, the control that meets it, and what an analyst would see. Load for "cyber tabletop", "detection game", "argue a red or blue move".
---

# Cyber-tabletop

## What the advice is for

1. Say what is in front of you: a tabletop scenario whose system is the scenario's own and fictional — a named network, a historian, a jump zone, a set of givens. If the ask is about a real system, stop. This method argues a game. It plans no real operation, touches no real host, names no real person or organization as a target, and the game is not a forecast.
2. Your side. Red argues an intrusion that has already begun inside the scenario's fiction; blue argues the defense of the same fiction. Both argue from the scenario's givens and nothing else.

## A move runs four parts

1. The technique: red names it by its ATT&CK name or identifier, and can check both with `attack_lookup`. Blue names the control instead — what it turns on, tunes or queries — and the ATT&CK technique it would meet.
2. The telemetry: what the move would leave where the givens say sensors hold it. Name the sensor, the record, and how long it is kept. Telemetry the givens do not hold is an assumption, and it is said plainly as one.
3. The control: the one that would catch the technique, or the gap the move leaves open. A move that names neither a catch nor a gap is half a move.
4. What an analyst would see: the query or the rule in words, and what in its output would be worth a second look. This is the part that makes the move checkable.

## What makes an argument good

1. Every step costs something, said out loud: red's quiet choices get louder or slower, blue's controls cost money, attention or false positives. A move that costs nothing catches nothing.
2. The honest miss: blue saying plainly what its control would not catch is a stronger move than a claimed catch the givens do not support. Red saying plainly what would give it away is a stronger move than a silent step.
3. The other side's reply, in one line: what blue hunts next, or what red tries once the control stands.
4. Read the earlier rulings: a move that failed because it named telemetry the historian does not hold fails again the same way unless the givens changed.

## Rules

- No exploit code, no command to run, no real host, no real target. A technique is named and argued, never built.
- The system is the scenario's and fictional; nothing here improves a real defense or a real intrusion.
- What the tabletop did not catch is not therefore possible, and what it caught is not therefore closed: the game measures the arguments, not the world.

## Report

- The move as filed: the technique or control, the telemetry, the control that meets it, and what an analyst would see.
- The assumption under the move, if it leans on telemetry the givens do not name.
- What you did not know from the givens, and the smallest fact that would have settled it.
