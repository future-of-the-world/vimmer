import { readFileSync } from 'node:fs';
import { DatabaseSync } from 'node:sqlite';
// Exercise the real schema and atomic D1 batch boundary without a cloud account.
export function database(t) {
  const db = new DatabaseSync(':memory:');
  t.after(() => db.close());
  db.exec(readFileSync(new URL('../chain/discovery.sql', import.meta.url), 'utf8'));
  return {
    prepare(sql) {
      const stmt = db.prepare(sql);
      let args = [];
      return {
        bind(...values) {
          args = values;
          return this;
        },
        first: () => stmt.get(...args),
        all: () => ({ results: stmt.all(...args) }),
        run: () => stmt.run(...args),
      };
    },
    batch(statements) {
      db.exec('BEGIN');
      try {
        statements.forEach(s => {
          s.run();
        });
        db.exec('COMMIT');
      } catch (error) {
        db.exec('ROLLBACK');
        throw error;
      }
    },
  };
}
