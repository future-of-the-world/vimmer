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
-- Each state names a content-addressed StateInit in R2. A quote is an
-- unsigned maintenance proposal, never authority to spend treasury funds.
CREATE TABLE IF NOT EXISTS item_rent (
  id TEXT PRIMARY KEY, lt TEXT NOT NULL, state TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'pending', review INTEGER NOT NULL DEFAULT 0,
  measured INTEGER, amount TEXT, rate INTEGER
) STRICT;
CREATE INDEX IF NOT EXISTS rent_deadline ON item_rent(review,id);
CREATE INDEX IF NOT EXISTS rent_schedule ON item_rent(rate,review);
CREATE INDEX IF NOT EXISTS rent_proposals ON item_rent(measured,id) WHERE amount IS NOT NULL;
CREATE INDEX IF NOT EXISTS pending_drawings ON registered_items(id) WHERE owner IS NULL;

-- Only directories using independent v1 pages have rows here. Generation
-- and child addresses are learned from the parent, never from an empty page.
CREATE TABLE IF NOT EXISTS claim_pages (
  address TEXT PRIMARY KEY, parent TEXT NOT NULL, prefix TEXT NOT NULL,
  generation TEXT, state TEXT, status TEXT NOT NULL DEFAULT 'pending',
  review INTEGER NOT NULL DEFAULT 0, measured INTEGER, rate INTEGER, amount TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS claim_review ON claim_pages(review,address);
CREATE INDEX IF NOT EXISTS claim_rate ON claim_pages(rate,review);
CREATE INDEX IF NOT EXISTS claim_proposals ON claim_pages(measured,address) WHERE amount IS NOT NULL;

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

-- A wallet token is not globally unique. Retain the originating message hash
-- and refuse ambiguous outcomes rather than picking a competing registration.
CREATE TABLE IF NOT EXISTS payment_quotes (
  message TEXT PRIMARY KEY, payer TEXT NOT NULL, token TEXT NOT NULL, id TEXT NOT NULL,
  controller TEXT NOT NULL, pricing TEXT NOT NULL, handle TEXT NOT NULL,
  lt TEXT NOT NULL, price TEXT, recovery TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS wallet_tokens ON payment_quotes(payer,token);
CREATE INDEX IF NOT EXISTS wallet_recovery ON payment_quotes(payer,lt DESC);
CREATE TABLE IF NOT EXISTS payment_receipts (
  message TEXT PRIMARY KEY, payer TEXT NOT NULL, token TEXT NOT NULL, issuer TEXT NOT NULL,
  lt TEXT NOT NULL, kind TEXT NOT NULL, id TEXT, amount TEXT NOT NULL,
  delivered INTEGER NOT NULL DEFAULT 0, checked INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX IF NOT EXISTS receipt_attempt ON payment_receipts(payer,token);
CREATE INDEX IF NOT EXISTS awaiting_delivery ON payment_receipts(checked) WHERE delivered=0;
CREATE TABLE IF NOT EXISTS reconciliation (singleton INTEGER PRIMARY KEY CHECK(singleton=1), due INTEGER NOT NULL) STRICT;
-- Discard the extra wallet recovery copy after a verified successful mint.
-- R2 holds the canonical VMA. Either stream may be replayed first.
CREATE TRIGGER IF NOT EXISTS clear_minted_quote AFTER UPDATE OF delivered ON payment_receipts
WHEN NEW.delivered=1 AND NEW.kind='minted' BEGIN
  UPDATE payment_quotes SET recovery=NULL WHERE payer=NEW.payer AND token=NEW.token
    AND id=NEW.id AND controller=NEW.issuer AND lt<NEW.lt;
END;
CREATE TRIGGER IF NOT EXISTS skip_minted_recovery AFTER INSERT ON payment_quotes
WHEN EXISTS(SELECT 1 FROM payment_receipts WHERE payer=NEW.payer AND token=NEW.token AND id=NEW.id
   AND issuer=NEW.controller AND lt>NEW.lt AND delivered=1 AND kind='minted') BEGIN
  UPDATE payment_quotes SET recovery=NULL WHERE message=NEW.message;
END;
CREATE TABLE IF NOT EXISTS transfer_sync (
  singleton INTEGER PRIMARY KEY CHECK(singleton=1), lt TEXT NOT NULL, page INTEGER NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS owner_checks (id TEXT PRIMARY KEY, lt TEXT NOT NULL, requested INTEGER NOT NULL) STRICT;
CREATE INDEX IF NOT EXISTS owner_queue ON owner_checks(requested);
CREATE INDEX IF NOT EXISTS item_address ON registered_items(address);

-- A single transaction seeds a populated database; subsequent releases never recount.
CREATE TABLE IF NOT EXISTS registered_total(singleton INTEGER PRIMARY KEY CHECK(singleton=1),n INTEGER NOT NULL) STRICT;
CREATE TRIGGER IF NOT EXISTS count_registration AFTER INSERT ON registered_items BEGIN
 UPDATE registered_total SET n=n+1 WHERE singleton=1;
END;
CREATE TRIGGER IF NOT EXISTS count_removal AFTER DELETE ON registered_items BEGIN
 UPDATE registered_total SET n=n-1 WHERE singleton=1;
END;
INSERT OR IGNORE INTO registered_total SELECT 1,(SELECT count(*) FROM registered_items)
 WHERE NOT EXISTS(SELECT 1 FROM registered_total);
CREATE INDEX IF NOT EXISTS open_recovery ON payment_quotes(payer,lt DESC) WHERE recovery IS NOT NULL;
-- Only unfinished work lives here. The immutable, content-addressed events live in private R2.
CREATE TABLE IF NOT EXISTS event_outbox(
 digest BLOB PRIMARY KEY, lane TEXT NOT NULL, due INTEGER NOT NULL DEFAULT 0
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS dispatch_due ON event_outbox(lane,due);
CREATE TABLE IF NOT EXISTS publishing(id TEXT PRIMARY KEY,digest BLOB NOT NULL) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS publishing_batch ON publishing(digest);

-- Only final, matched and published sales can retire both working records.
-- Preserve both message identities for replay, including after a cursor reset.
CREATE TABLE IF NOT EXISTS published_sales(
 payer TEXT NOT NULL, token TEXT NOT NULL, id BLOB NOT NULL,
 quote TEXT NOT NULL UNIQUE, receipt TEXT NOT NULL UNIQUE,
 PRIMARY KEY(payer,token)
) STRICT, WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS replay_quote BEFORE INSERT ON payment_quotes
 WHEN EXISTS(SELECT 1 FROM published_sales WHERE quote=NEW.message)
 BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS replay_receipt BEFORE INSERT ON payment_receipts
 WHEN EXISTS(SELECT 1 FROM published_sales WHERE receipt=NEW.message)
 BEGIN SELECT RAISE(IGNORE); END;
CREATE INDEX IF NOT EXISTS delivered_sales ON payment_receipts(id) WHERE kind='minted' AND delivered=1;
