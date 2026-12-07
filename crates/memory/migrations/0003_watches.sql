-- The watches: a feed, a page or a query a run reads again on its own, so that what a source
-- published since the last look is kept and shown. A watch is on a source, never on a person.
-- 0001 promised that no table holds a file's contents, and 0002 restated it for the sources.
-- These hold the names a user gave, and which items a run has already seen. Never a prompt,
-- never a reply.

CREATE TABLE watches (
    id    INTEGER PRIMARY KEY AUTOINCREMENT,
    name  TEXT    NOT NULL UNIQUE,
    kind  TEXT    NOT NULL CHECK (kind IN ('feed', 'page', 'search', 'gdelt')),
    -- A feed's or a page's address, or the words a search asks.
    target TEXT   NOT NULL,
    -- Only this domain, where the source can be told one.
    site  TEXT    NOT NULL DEFAULT '',
    -- Minutes between runs; the loop looks this often, on its own tick.
    interval_minutes INTEGER NOT NULL DEFAULT 15,
    -- When the last run that saw the source ended, empty until one did.
    last_run TEXT NOT NULL DEFAULT '',
    -- The `gdelt` kind keeps here how many articles matched, by day, as the last run counted
    -- them. The other kinds leave it empty.
    last_volume TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);

-- One thing a run saw, so the next one knows what is new. `key` is the item itself: a feed
-- item's guid or address, a page's digest, an article's address.
CREATE TABLE watch_items (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    watch_id INTEGER NOT NULL REFERENCES watches (id) ON DELETE CASCADE,
    key      TEXT    NOT NULL,
    title    TEXT    NOT NULL DEFAULT '',
    url      TEXT    NOT NULL DEFAULT '',
    -- What the source dated it, when it says.
    published_at TEXT NOT NULL DEFAULT '',
    seen_at  TEXT    NOT NULL,
    UNIQUE (watch_id, key)
);

CREATE INDEX watch_items_by_watch ON watch_items (watch_id, seen_at);
