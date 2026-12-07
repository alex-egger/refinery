-- The analysis of competing hypotheses: a question, the hypotheses that could answer it, the
-- evidence rows, and the rating of every cell. A rating is the analyst's judgement, written down
-- so that it can be argued with; the numbers score inconsistency, and nothing here calls a
-- hypothesis true.

CREATE TABLE ach_matrices (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    question  TEXT NOT NULL,
    opened_at TEXT NOT NULL
);

-- One column of a matrix.
CREATE TABLE ach_hypotheses (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    matrix_id INTEGER NOT NULL REFERENCES ach_matrices (id) ON DELETE CASCADE,
    -- The column's place, counted from 1 in the order the matrix was opened with.
    number    INTEGER NOT NULL,
    text      TEXT    NOT NULL,
    UNIQUE (matrix_id, number)
);

-- One row of a matrix. It cites a stored source: no row is written without one. The number is
-- kept without a reference to `sources`, because a source can leave the file when the cap makes
-- room, and the analysis outlives its snapshot; show says when the snapshot is gone.
CREATE TABLE ach_evidence (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    matrix_id INTEGER NOT NULL REFERENCES ach_matrices (id) ON DELETE CASCADE,
    -- The stored source the evidence came from, as [S12].
    source_id INTEGER NOT NULL CHECK (source_id > 0),
    -- The row's place, counted from 1 in the order the rows were added.
    number    INTEGER NOT NULL,
    text      TEXT    NOT NULL,
    added_at  TEXT    NOT NULL,
    UNIQUE (matrix_id, number)
);

-- One cell of a matrix. Heuer's scale: 2 very inconsistent, 1 inconsistent, 0 neutral,
-- -1 consistent, -2 very consistent.
CREATE TABLE ach_ratings (
    matrix_id     INTEGER NOT NULL REFERENCES ach_matrices (id) ON DELETE CASCADE,
    evidence_id   INTEGER NOT NULL REFERENCES ach_evidence (id) ON DELETE CASCADE,
    hypothesis_id INTEGER NOT NULL REFERENCES ach_hypotheses (id) ON DELETE CASCADE,
    score         INTEGER NOT NULL CHECK (score BETWEEN -2 AND 2),
    -- Why the cell reads as it does, so the judgement can be argued with.
    note          TEXT    NOT NULL DEFAULT '',
    -- Who set it: `model` for the tool, `user` for `/ach rate`, which overrides.
    set_by        TEXT    NOT NULL DEFAULT 'model' CHECK (set_by IN ('model', 'user')),
    set_at        TEXT    NOT NULL,
    PRIMARY KEY (matrix_id, evidence_id, hypothesis_id)
);
