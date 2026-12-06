-- The dossier: the entities an analysis keeps, their aliases, and the relations a stored source
-- states between them. No row without a source: the citation of a kept source is what puts an
-- entity here, and what links two of them. Nothing is inferred, nothing is linked on
-- resemblance, and the graph names no one a suspect.

CREATE TABLE dossier_entities (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT    NOT NULL CHECK (kind IN (
        'person', 'organisation', 'place', 'event', 'vessel', 'aircraft', 'programme')),
    name TEXT    NOT NULL,
    note TEXT    NOT NULL DEFAULT '',
    -- The kept source the entity was added from, cited as [S12].
    source_id INTEGER NOT NULL REFERENCES sources (id) ON DELETE CASCADE,
    added_at  TEXT    NOT NULL,
    UNIQUE (name)
);

CREATE INDEX dossier_entities_by_source ON dossier_entities (source_id);

-- Another name the same entity is known by. A name held by one entity cannot be an alias of
-- another: the tools refuse that, so a citation never points at two.
CREATE TABLE dossier_aliases (
    entity_id INTEGER NOT NULL REFERENCES dossier_entities (id) ON DELETE CASCADE,
    alias     TEXT    NOT NULL,
    UNIQUE (entity_id, alias)
);

CREATE INDEX dossier_aliases_by_entity ON dossier_aliases (entity_id);

-- The index over the entities follows the table by itself: one trigger on each write.
CREATE VIRTUAL TABLE dossier_entities_fts USING fts5 (
    name,
    note,
    content = 'dossier_entities',
    content_rowid = 'id',
    tokenize = 'porter unicode61'
);

CREATE TRIGGER dossier_entities_indexed AFTER INSERT ON dossier_entities BEGIN
    INSERT INTO dossier_entities_fts (rowid, name, note) VALUES (new.id, new.name, new.note);
END;

CREATE TRIGGER dossier_entities_unindexed AFTER DELETE ON dossier_entities BEGIN
    INSERT INTO dossier_entities_fts (dossier_entities_fts, rowid, name, note)
    VALUES ('delete', old.id, old.name, old.note);
END;

CREATE TRIGGER dossier_entities_reindexed AFTER UPDATE OF name, note ON dossier_entities BEGIN
    INSERT INTO dossier_entities_fts (dossier_entities_fts, rowid, name, note)
    VALUES ('delete', old.id, old.name, old.note);
    INSERT INTO dossier_entities_fts (rowid, name, note) VALUES (new.id, new.name, new.note);
END;

CREATE TABLE dossier_relations (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    from_id INTEGER NOT NULL REFERENCES dossier_entities (id) ON DELETE CASCADE,
    to_id   INTEGER NOT NULL REFERENCES dossier_entities (id) ON DELETE CASCADE,
    -- What the source calls it: `owns`, `subsidiary_of`, `met`, `paid`.
    verb    TEXT    NOT NULL,
    -- The kept source that states the relation, cited as [S12]. A relation without one is not
    -- kept.
    source_id   INTEGER NOT NULL REFERENCES sources (id) ON DELETE CASCADE,
    -- The date the source dates the relation to, empty when it dates none.
    as_of       TEXT    NOT NULL DEFAULT '',
    note        TEXT    NOT NULL DEFAULT '',
    recorded_at TEXT    NOT NULL,
    -- One source states a relation once; another source that states it too keeps its own row.
    UNIQUE (from_id, to_id, verb, source_id)
);

CREATE INDEX dossier_relations_by_from ON dossier_relations (from_id);
CREATE INDEX dossier_relations_by_to ON dossier_relations (to_id);
