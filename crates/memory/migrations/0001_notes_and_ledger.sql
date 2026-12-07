-- Notes the model chose to keep, and a ledger of what each run cost and did.
-- No table here holds a prompt, a reply, or a file's contents.

CREATE TABLE sessions (
    id          INTEGER PRIMARY KEY,
    -- The tab this run served, counted from 1; 0 for a run that had none.
    tab         INTEGER NOT NULL,
    pid         INTEGER NOT NULL,
    workspace   TEXT    NOT NULL,
    opened_at   TEXT    NOT NULL
);

CREATE TABLE memories (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    scope       TEXT    NOT NULL CHECK (scope IN ('workspace', 'global')),
    -- The workspace a `workspace` note belongs to. Empty for a global one.
    workspace   TEXT    NOT NULL,
    kind        TEXT    NOT NULL CHECK (kind IN ('fact', 'how_to', 'decision', 'preference')),
    text        TEXT    NOT NULL,
    origin      TEXT    NOT NULL,
    created_at  TEXT    NOT NULL,
    updated_at  TEXT    NOT NULL,
    recalled    INTEGER NOT NULL DEFAULT 0,
    -- The same words are one note, however many times they are saved.
    UNIQUE (scope, workspace, text)
);

-- The index over the notes follows the table by itself: one trigger on each write.
CREATE VIRTUAL TABLE memories_fts USING fts5 (
    text,
    content = 'memories',
    content_rowid = 'id',
    tokenize = 'porter unicode61'
);

CREATE TRIGGER memories_indexed AFTER INSERT ON memories BEGIN
    INSERT INTO memories_fts (rowid, text) VALUES (new.id, new.text);
END;

CREATE TRIGGER memories_unindexed AFTER DELETE ON memories BEGIN
    INSERT INTO memories_fts (memories_fts, rowid, text) VALUES ('delete', old.id, old.text);
END;

CREATE TRIGGER memories_reindexed AFTER UPDATE OF text ON memories BEGIN
    INSERT INTO memories_fts (memories_fts, rowid, text) VALUES ('delete', old.id, old.text);
    INSERT INTO memories_fts (rowid, text) VALUES (new.id, new.text);
END;

CREATE TABLE model_requests (
    session_id        INTEGER NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    -- `root`, or the role of the worker that made the call.
    agent             TEXT    NOT NULL,
    model             TEXT    NOT NULL,
    input_tokens      INTEGER NOT NULL,
    output_tokens     INTEGER NOT NULL,
    reasoning_tokens INTEGER NOT NULL,
    cached_tokens     INTEGER NOT NULL,
    cost_usd          REAL    NOT NULL,
    latency_ms        INTEGER NOT NULL,
    recorded_at       TEXT    NOT NULL
);

CREATE INDEX model_requests_by_session ON model_requests (session_id);

CREATE TABLE tool_runs (
    session_id  INTEGER NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    agent       TEXT    NOT NULL,
    tool        TEXT    NOT NULL,
    class       TEXT    NOT NULL,
    outcome     TEXT    NOT NULL CHECK (outcome IN ('ok', 'error', 'denied')),
    asked_user  INTEGER NOT NULL DEFAULT 0,
    -- Null when the call was refused before it could start.
    duration_ms INTEGER,
    recorded_at TEXT    NOT NULL
);

CREATE INDEX tool_runs_by_session ON tool_runs (session_id);
