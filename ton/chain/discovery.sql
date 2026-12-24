-- Apply once to an empty D1 database for this network and Collection.
-- Rebuild by replaying into a fresh database, not by skipping transactions.
-- Databases created before drawing_bytes: ALTER TABLE checkpoint ADD COLUMN
-- generation INTEGER NOT NULL DEFAULT 0; then create drawing_bytes below.
CREATE TABLE drawings (
    name TEXT PRIMARY KEY,
    id BLOB NOT NULL CHECK (length(id) = 32)
) WITHOUT ROWID;

-- Drawing bytes keyed by content hash, stored only after a chain read proved
-- the Item active with the pinned code. Written by PUT /api/drawings/<id> and
-- by the preview Worker's first render; read by the preview Worker.
CREATE TABLE drawing_bytes (
    id BLOB PRIMARY KEY CHECK (length(id) = 32),
    bytes BLOB NOT NULL CHECK (length(bytes) BETWEEN 1 AND 262144)
) WITHOUT ROWID;

-- Both ingestion paths invalidate cached search pages via generation.
-- ready describes history coverage for monitoring, not search availability.
CREATE TABLE checkpoint (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    collection TEXT NOT NULL,
    lt TEXT NOT NULL,
    hash TEXT NOT NULL,
    ready INTEGER NOT NULL,
    generation INTEGER NOT NULL DEFAULT 0
);
