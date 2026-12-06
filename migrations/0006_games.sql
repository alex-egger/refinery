-- A played game: its scenario's title and situation, one row per side, per turn, per move made,
-- and the indicators the after-action leaf wrote. Nothing here is a prompt or a reply: a move is
-- the argument a side chose to make, a ruling is the referee's word on it, and a private brief is
-- the scenario's own fiction. The ground truth a scenario may carry is never stored: it is the
-- referee's reading, and the referee is a person.

CREATE TABLE games (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    -- The scenario's file name without `.toml`, as `wargame show strait` takes it.
    slug         TEXT    NOT NULL,
    title        TEXT    NOT NULL,
    situation    TEXT    NOT NULL,
    turns        INTEGER NOT NULL,
    -- The cap the game was played under, whatever the configuration said at start.
    max_cost_usd REAL    NOT NULL,
    started_at   TEXT    NOT NULL,
    finished_at  TEXT    NOT NULL DEFAULT '',
    -- Why it stopped: `played out`, `cost cap`, or a note from the referee.
    stop_reason  TEXT    NOT NULL DEFAULT '',
    cost_usd     REAL    NOT NULL DEFAULT 0,
    -- What the after-action leaf wrote, when one ran. Empty until then.
    analysis     TEXT    NOT NULL DEFAULT ''
);

CREATE INDEX games_by_slug ON games (slug, started_at);

CREATE TABLE game_sides (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    game_id   INTEGER NOT NULL REFERENCES games (id) ON DELETE CASCADE,
    -- The `[sides.<id>]` key of the scenario file, as `blue`, `red`.
    side_id   TEXT    NOT NULL,
    name      TEXT    NOT NULL,
    objective TEXT    NOT NULL,
    -- What the side may argue with, and what it may not, as the scenario gives them.
    can       TEXT    NOT NULL DEFAULT '',
    cannot    TEXT    NOT NULL DEFAULT '',
    -- The side's own brief. Never shown to another side, never to the log's reader.
    private_brief TEXT NOT NULL DEFAULT '',
    model     TEXT    NOT NULL DEFAULT '',
    -- The name the ledger and `/usage` record this side's calls under.
    label     TEXT    NOT NULL,
    UNIQUE (game_id, side_id)
);

CREATE TABLE game_turns (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    game_id    INTEGER NOT NULL REFERENCES games (id) ON DELETE CASCADE,
    turn       INTEGER NOT NULL,
    started_at TEXT    NOT NULL,
    UNIQUE (game_id, turn)
);

CREATE TABLE game_moves (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    game_id      INTEGER NOT NULL REFERENCES games (id) ON DELETE CASCADE,
    turn         INTEGER NOT NULL,
    side_id      TEXT    NOT NULL,
    -- What the side wants, its argument, and the action it would take.
    intent       TEXT    NOT NULL,
    argument     TEXT    NOT NULL,
    action       TEXT    NOT NULL,
    -- The side's note to itself, shown later to that side alone.
    private_note TEXT    NOT NULL DEFAULT '',
    -- The outcome the side argued its move would have.
    outcome      TEXT    NOT NULL DEFAULT '',
    -- The referee's word: `ok`, `part` or `fail`, empty until ruled, with the reason.
    ruling       TEXT    NOT NULL DEFAULT '',
    ruling_reason TEXT   NOT NULL DEFAULT '',
    made_at      TEXT    NOT NULL
);

CREATE INDEX game_moves_by_game ON game_moves (game_id, turn, side_id);

-- An indicator the after-action leaf wrote: something observable that a side's assumption rests
-- on. One that can be given a query becomes a watch.
CREATE TABLE game_indicators (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    game_id INTEGER NOT NULL REFERENCES games (id) ON DELETE CASCADE,
    -- The side whose assumption it watches, when the leaf said.
    side_id TEXT    NOT NULL DEFAULT '',
    turn    INTEGER NOT NULL DEFAULT 0,
    text    TEXT    NOT NULL,
    query   TEXT    NOT NULL DEFAULT ''
);

CREATE INDEX game_indicators_by_game ON game_indicators (game_id);
