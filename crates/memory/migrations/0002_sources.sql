-- What the tools fetched, kept so that a report can cite it: a page, a Wayback capture, a feed
-- item, a file added to the library, an API answer. Each is a dated snapshot with a number.
-- 0001 promised that no table holds a file's contents. These hold what a tool fetched, or what the
-- user named for the library: never a prompt, never a reply.

CREATE TABLE sources (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    url          TEXT    NOT NULL,
    final_url    TEXT    NOT NULL,
    origin       TEXT    NOT NULL CHECK (origin IN ('web', 'wayback', 'feed', 'library', 'api')),
    fetched_at   TEXT    NOT NULL,
    -- What the source dates it, when it says. Empty when it does not.
    published_at TEXT    NOT NULL DEFAULT '',
    -- Where a library file is in the workspace. Empty for the rest.
    path         TEXT    NOT NULL DEFAULT '',
    title        TEXT    NOT NULL,
    content_type TEXT    NOT NULL,
    -- How the call ended, as the answer said it.
    status       INTEGER NOT NULL,
    -- Of the bytes as they came.
    sha256       TEXT    NOT NULL,
    bytes        INTEGER NOT NULL
);

CREATE INDEX sources_by_url ON sources (url, fetched_at);
CREATE INDEX sources_by_path ON sources (path);

-- The text of a source, in units: a page of a PDF, a block of a page, a sheet, an item. There is
-- always at least one, and together they are the whole of what was fetched.
CREATE TABLE pages (
    id        INTEGER PRIMARY KEY,
    source_id INTEGER NOT NULL REFERENCES sources (id) ON DELETE CASCADE,
    unit      INTEGER NOT NULL,
    -- `page 3`, `block 2`, `sheet 1`.
    label     TEXT    NOT NULL,
    text      TEXT    NOT NULL,
    UNIQUE (source_id, unit)
);

CREATE INDEX pages_by_source ON pages (source_id);

-- The index over the units follows the table by itself: one trigger on each write.
CREATE VIRTUAL TABLE pages_fts USING fts5 (
    label,
    text,
    content = 'pages',
    content_rowid = 'id',
    tokenize = 'porter unicode61'
);

CREATE TRIGGER pages_indexed AFTER INSERT ON pages BEGIN
    INSERT INTO pages_fts (rowid, label, text) VALUES (new.id, new.label, new.text);
END;

CREATE TRIGGER pages_unindexed AFTER DELETE ON pages BEGIN
    INSERT INTO pages_fts (pages_fts, rowid, label, text) VALUES ('delete', old.id, old.label, old.text);
END;

-- What a key with a daily limit has spent, a day and a source at a time.
CREATE TABLE api_calls (
    day    TEXT    NOT NULL,
    source TEXT    NOT NULL,
    calls  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (day, source)
);
