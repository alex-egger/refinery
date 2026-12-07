-- A decision, weighed in the file: the question and its options, the criteria and their
-- weights, a score per option and criterion with the reason it was given, the register of
-- risks, and the decision points that would reopen it. A score is an argument written down
-- with its reason, and not a measurement: nothing here decides, and a pair nobody scored is
-- never read as a zero.

CREATE TABLE decisions (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    -- The question folded to a name: `decisions/<slug>.md` is written under it.
    slug      TEXT    NOT NULL UNIQUE,
    question  TEXT    NOT NULL,
    opened_at TEXT    NOT NULL
);

-- The options `open` was given, in the order it was given them.
CREATE TABLE decision_options (
    decision_id INTEGER NOT NULL REFERENCES decisions (id) ON DELETE CASCADE,
    number      INTEGER NOT NULL,
    name        TEXT    NOT NULL,
    UNIQUE (decision_id, name)
);

CREATE INDEX decision_options_by_decision ON decision_options (decision_id);

CREATE TABLE decision_criteria (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    decision_id INTEGER NOT NULL REFERENCES decisions (id) ON DELETE CASCADE,
    name        TEXT    NOT NULL,
    -- A positive weight; the share of the whole a criterion holds is its weight over their sum.
    weight      REAL    NOT NULL CHECK (weight > 0),
    UNIQUE (decision_id, name)
);

CREATE INDEX decision_criteria_by_decision ON decision_criteria (decision_id);

-- One score a pair: scoring the same pair again replaces the one there. An option or a
-- criterion the decision does not hold cannot be scored, so both are foreign keys.
CREATE TABLE decision_scores (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    decision_id INTEGER NOT NULL REFERENCES decisions (id) ON DELETE CASCADE,
    option_name TEXT    NOT NULL,
    criterion   TEXT    NOT NULL,
    -- 1 barely counts for the option on this criterion, 5 counts fully.
    score       INTEGER NOT NULL CHECK (score BETWEEN 1 AND 5),
    -- Why the option reads as it does: a score is never kept without one.
    reason      TEXT    NOT NULL,
    scored_at   TEXT    NOT NULL,
    UNIQUE (decision_id, option_name, criterion),
    FOREIGN KEY (decision_id, option_name)
        REFERENCES decision_options (decision_id, name) ON DELETE CASCADE,
    FOREIGN KEY (decision_id, criterion)
        REFERENCES decision_criteria (decision_id, name) ON DELETE CASCADE
);

CREATE INDEX decision_scores_by_decision ON decision_scores (decision_id);

-- The register: what could go wrong, how likely, what it costs if it lands, and what is done
-- about it beforehand.
CREATE TABLE decision_risks (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    decision_id INTEGER NOT NULL REFERENCES decisions (id) ON DELETE CASCADE,
    text        TEXT    NOT NULL,
    likelihood  TEXT    NOT NULL,
    impact      TEXT    NOT NULL,
    mitigation  TEXT    NOT NULL,
    added_at    TEXT    NOT NULL
);

CREATE INDEX decision_risks_by_decision ON decision_risks (decision_id);

-- What would reopen the decision, and the options it would then hold. When a query can be run
-- for the trigger, the decision point became a watch, and its name is kept here.
CREATE TABLE decision_points (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    decision_id  INTEGER NOT NULL REFERENCES decisions (id) ON DELETE CASCADE,
    trigger_text TEXT    NOT NULL,
    options      TEXT    NOT NULL DEFAULT '',
    watch        TEXT    NOT NULL DEFAULT '',
    added_at     TEXT    NOT NULL
);

CREATE INDEX decision_points_by_decision ON decision_points (decision_id);
