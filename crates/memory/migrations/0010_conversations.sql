-- A conversation: what a tab sent and what came back, kept so that a later run can take it up
-- again with `/resume`. This is the one table in the file that holds prompts and replies, in
-- plain text, with a key of the run that came back in them taken out. `[memory]
-- conversations = false` saves none of them to it, `/resume forget <id>` removes one, and the
-- newest hundred a workspace has had are kept. A picture, a sound or a document in the history
-- is not kept: a line stands in its place.

CREATE TABLE conversations (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    workspace   TEXT    NOT NULL,
    title       TEXT    NOT NULL,
    -- How many times the row has been written. A write is refused when the row is newer.
    revision    INTEGER NOT NULL,
    -- The mode the tab answered in, if any: `build`, `design`, or empty.
    mode        TEXT    NOT NULL DEFAULT '',
    -- The prompts the user sent.
    turns       INTEGER NOT NULL,
    tokens      INTEGER NOT NULL,
    cost_usd    REAL    NOT NULL,
    -- The history as JSON.
    messages    TEXT    NOT NULL,
    created_at  TEXT    NOT NULL,
    updated_at  TEXT    NOT NULL
);

CREATE INDEX conversations_by_workspace ON conversations (workspace, updated_at DESC);
