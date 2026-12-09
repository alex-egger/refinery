-- One attempt: a run that settled, what it ran as, how it ended, and the source it ran
-- against. The ledger beside it holds counts and names; this holds no prompt and no reply,
-- only enough to answer "what was tried, on what, and how did it end" once the process is
-- gone. Without it the loop cannot close: nothing recorded what an earlier run attempted.

CREATE TABLE attempts (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    -- The run's own id, so two hooks riding one run cannot write it twice.
    run_id             TEXT    NOT NULL UNIQUE,
    session_id         INTEGER NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    -- `root`, or the label of the worker it rode on: a role, or a side's own name.
    agent              TEXT    NOT NULL,
    -- `root`, `worker`, or `briefed`.
    kind               TEXT    NOT NULL,
    model              TEXT    NOT NULL,
    outcome            TEXT    NOT NULL CHECK (outcome IN ('ok', 'error')),
    -- Why it ended in an error, one bounded line. Never a reply.
    detail             TEXT    NOT NULL DEFAULT '',
    -- What the workspace's source was when the attempt ran: `<head>`, or `<head>-dirty`.
    source_fingerprint TEXT    NOT NULL DEFAULT '',
    started_at         TEXT    NOT NULL,
    ended_at           TEXT    NOT NULL
);

CREATE INDEX attempts_by_session ON attempts (session_id, id);
CREATE INDEX attempts_by_fingerprint ON attempts (source_fingerprint);
