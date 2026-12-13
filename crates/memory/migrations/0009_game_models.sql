-- Which model answered a game, and which answered each of its sides. A game's own model is
-- what every leaf that names none of its own runs on: the white cell, the after-action, and
-- a side whose scenario names no model. A side's is the one that answered that side, so a
-- game that put two models at one table says which was which. A game played before this
-- column existed reads as the empty string: its log then says nothing about the model
-- rather than guessing one.
ALTER TABLE games ADD COLUMN model TEXT NOT NULL DEFAULT '';
