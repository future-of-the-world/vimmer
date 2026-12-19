-- Apply once to an empty D1 database for this network and Collection.
-- Rebuild by replaying into a fresh database, not by skipping transactions.
CREATE TABLE drawings (
    name TEXT PRIMARY KEY,
    id BLOB NOT NULL CHECK (length(id) = 32)
) WITHOUT ROWID;

CREATE TABLE checkpoint (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    collection TEXT NOT NULL,
    lt TEXT NOT NULL,
    hash TEXT NOT NULL,
    ready INTEGER NOT NULL
);
