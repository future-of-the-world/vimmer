-- New engine storage. The existing per-collection D1 can be reused without
-- importing or modifying its former discovery index.
CREATE TABLE IF NOT EXISTS collection_sync (
  singleton INTEGER PRIMARY KEY CHECK(singleton=1), collection TEXT NOT NULL,
  pins TEXT NOT NULL, lt TEXT NOT NULL, hash TEXT NOT NULL,
  head_lt TEXT NOT NULL, head_hash TEXT NOT NULL, observed INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS registered_items (
  id TEXT PRIMARY KEY, registered_lt TEXT NOT NULL,
  name TEXT UNIQUE COLLATE NOCASE, owner TEXT, address TEXT,
  lt TEXT, hash TEXT, stale INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS gallery_order ON registered_items(registered_lt DESC,id);
CREATE INDEX IF NOT EXISTS wallet_order ON registered_items(owner,registered_lt DESC,id);
CREATE INDEX IF NOT EXISTS missing_art ON registered_items(id) WHERE owner IS NULL;
CREATE TABLE IF NOT EXISTS artwork (id TEXT PRIMARY KEY, encoded TEXT NOT NULL);

-- One replaceable live observation. Historical totals stay in MONITOR.
CREATE TABLE IF NOT EXISTS live_status (
  singleton INTEGER PRIMARY KEY CHECK(singleton=1), collection TEXT NOT NULL,
  observed INTEGER NOT NULL, seqno INTEGER NOT NULL,
  reference INTEGER NOT NULL, data TEXT NOT NULL CHECK(json_valid(data))
);

-- One cursor per collection, not a timestamp write per unchanged NFT.
CREATE TABLE IF NOT EXISTS ownership_sweep (
  singleton INTEGER PRIMARY KEY CHECK(singleton=1),
  cursor TEXT NOT NULL, started INTEGER NOT NULL, covered_since INTEGER
) STRICT;

-- Only verified outgoing wallet messages enter this per-collection ledger.
-- Neither draft bytes nor signing requests are uploaded.
CREATE TABLE IF NOT EXISTS mint_attempts (
  payer TEXT NOT NULL, token TEXT NOT NULL, id TEXT NOT NULL,
  controller TEXT NOT NULL, pricing TEXT NOT NULL,
  handle TEXT NOT NULL, observed INTEGER NOT NULL DEFAULT (unixepoch()),
  receipt TEXT CHECK(receipt IN ('minted','refunded','declined')),
  state TEXT NOT NULL DEFAULT 'submitted' CHECK(state IN ('submitted','minted','declined','drawing','name','refunded')),
  refund TEXT, registered INTEGER NOT NULL DEFAULT 0 CHECK(registered IN (0,1)),
  CHECK((receipt IS 'refunded') = (refund IS NOT NULL)),
  CHECK(state='submitted' OR receipt IS NOT NULL),
  PRIMARY KEY(payer,token,id,controller,pricing)
) STRICT, WITHOUT ROWID;
