use super::*;
use rusqlite::{Connection, params};
use std::path::Path;

pub struct Sqlite(Connection);

impl Sqlite {
    pub fn open(path: impl AsRef<Path>, collection: &Collection) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS checkpoint(
                singleton INTEGER PRIMARY KEY CHECK(singleton=1), scope TEXT NOT NULL,
                generation INTEGER NOT NULL DEFAULT 0, observed INTEGER,
                lt TEXT NOT NULL, hash TEXT NOT NULL, head_lt TEXT NOT NULL, head_hash TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS items(
                id TEXT PRIMARY KEY, attempted INTEGER NOT NULL DEFAULT 0,
                hint_until INTEGER,
                name TEXT UNIQUE COLLATE NOCASE, bytes BLOB, owner TEXT,
                lt TEXT, hash TEXT, observed INTEGER, stale INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS rotation ON items(attempted,id);
            CREATE INDEX IF NOT EXISTS hints ON items(hint_until) WHERE hint_until IS NOT NULL;",
        )?;
        let scope = collection.scope()?;
        db.execute("INSERT OR IGNORE INTO checkpoint(singleton,scope,lt,hash,head_lt,head_hash) VALUES(1,?1,'0',?2,'0',?2)",params![scope,TonHash::ZERO.to_hex()])?;
        ensure!(
            db.query_row(
                "SELECT scope FROM checkpoint WHERE singleton=1",
                [],
                |row| row.get::<_, String>(0)
            )? == scope,
            "database belongs to another collection or release"
        );
        Ok(Self(db))
    }
}

fn cursor(row: &rusqlite::Row, index: usize) -> Result<Cursor> {
    Ok(Cursor {
        lt: row.get::<_, String>(index)?.parse()?,
        hash: row.get::<_, String>(index + 1)?.parse()?,
    })
}

impl Reader for Sqlite {
    fn status(&self) -> Result<Status> {
        let mut stmt = self.0.prepare(
            "SELECT lt,hash,head_lt,head_hash,observed,
             (SELECT count(*) FROM items WHERE owner IS NOT NULL),
             (SELECT count(*) FROM items WHERE owner IS NULL),
             (SELECT count(*) FROM items WHERE stale=1) FROM checkpoint",
        )?;
        let mut rows = stmt.query([])?;
        let row = rows
            .next()?
            .ok_or_else(|| anyhow::anyhow!("missing checkpoint"))?;
        Ok(Status {
            synced: cursor(row, 0)?,
            head: cursor(row, 2)?,
            observed: row.get(4)?,
            drawings: row.get(5)?,
            pending: row.get(6)?,
            stale: row.get(7)?,
        })
    }

    fn drawing(&self, id: DrawingId) -> Result<Lookup> {
        let mut stmt = self
            .0
            .prepare("SELECT name,owner,bytes,lt,hash,observed,stale FROM items WHERE id=?")?;
        let mut rows = stmt.query([id.0.to_hex()])?;
        let Some(row) = rows.next()? else {
            return Ok(Lookup::Unknown);
        };
        let Some(owner) = row.get::<_, Option<String>>(1)? else {
            return Ok(Lookup::Pending);
        };
        Ok(Lookup::Available {
            drawing: Drawing {
                id,
                name: row.get(0)?,
                owner: owner.parse()?,
                bytes: row.get(2)?,
                last: cursor(row, 3)?,
                observed: row.get(5)?,
            },
            stale: row.get(6)?,
        })
    }
}

impl Storage for Sqlite {
    fn hint(&self, id: DrawingId) -> Result<()> {
        // A hint is not a registration. Repeated notifications neither extend
        // its lifetime nor reset a registered drawing's place in the rotation.
        self.0.execute(
            "INSERT OR IGNORE INTO items(id,hint_until)
            SELECT ?, generation+12 FROM checkpoint",
            [id.0.to_hex()],
        )?;
        Ok(())
    }

    fn plan(&self, limit: usize) -> Result<Plan> {
        let tx = self.0.unchecked_transaction()?;
        let mut checkpoint =
            tx.prepare("SELECT generation,lt,hash,head_lt,head_hash FROM checkpoint")?;
        let mut rows = checkpoint.query([])?;
        let row = rows
            .next()?
            .ok_or_else(|| anyhow::anyhow!("missing checkpoint"))?;
        // New registrations have attempted=0. Missing or invalid rows rejoin
        // the rotation at the back rather than blocking the next page.
        let mut next =
            tx.prepare("SELECT id,lt,hash,hint_until FROM items ORDER BY attempted,id LIMIT ?")?;
        let mut items = Vec::new();
        let mut known = BTreeMap::new();
        let mut pending = std::collections::BTreeSet::new();
        let mut candidates = next.query([limit])?;
        while let Some(row) = candidates.next()? {
            let id = DrawingId(row.get::<_, String>(0)?.parse()?);
            items.push(id);
            if row.get::<_, Option<String>>(1)?.is_some() {
                known.insert(id, cursor(row, 1)?);
            } else if row.get::<_, Option<i64>>(3)?.is_none() {
                pending.insert(id);
            }
        }
        Ok(Plan {
            known,
            pending,
            generation: row.get(0)?,
            synced: cursor(row, 1)?,
            head: cursor(row, 3)?,
            items,
        })
    }

    fn commit(&mut self, batch: Batch) -> Result<()> {
        let tx = self.0.transaction()?;
        let updated = tx.execute(
            "UPDATE checkpoint SET generation=generation+1,observed=?,lt=?,hash=?,head_lt=?,head_hash=? WHERE generation=?",
            params![batch.observed,batch.synced.lt.to_string(),batch.synced.hash.to_hex(),
                    batch.head.lt.to_string(),batch.head.hash.to_hex(),batch.generation])?;
        ensure!(updated == 1, "concurrent checkpoint change");
        for id in batch.registrations.into_keys() {
            tx.execute(
                "INSERT INTO items(id) VALUES(?) ON CONFLICT(id) DO UPDATE SET hint_until=NULL",
                [id.0.to_hex()],
            )?;
        }
        for (id, drawing) in batch.results {
            let key = id.0.to_hex();
            tx.execute(
                "UPDATE items SET attempted=?,stale=(owner IS NOT NULL) WHERE id=?",
                params![batch.generation + 1, key],
            )?;
            let d = match drawing {
                ItemUpdate::Unavailable => continue,
                ItemUpdate::Current => {
                    tx.execute("UPDATE items SET stale=0 WHERE id=?", [key])?;
                    continue;
                }
                ItemUpdate::Verified(d) => d,
            };
            ensure!(d.id == id, "mismatched result");
            // Fixed-width decimal keeps all unsigned 64-bit LTs ordered in SQLite.
            // An older provider response must not reverse a transfer.
            tx.execute(
                "UPDATE items SET name=?1,bytes=?2,owner=?3,lt=?4,hash=?5,observed=?6,stale=0
                WHERE id=?7 AND hint_until IS NULL AND (lt IS NULL OR (name=?1 COLLATE BINARY AND bytes=?2 AND
                    (lt<?4 OR (lt=?4 AND hash=?5 AND owner=?3))))",
                params![
                    d.name,
                    d.bytes,
                    d.owner.to_hex(),
                    format!("{:020}", d.last.lt),
                    d.last.hash.to_hex(),
                    d.observed,
                    key
                ],
            )?;
        }
        tx.execute(
            "DELETE FROM items WHERE hint_until<=?",
            [batch.generation + 1],
        )?;
        tx.commit()?;
        Ok(())
    }
}
