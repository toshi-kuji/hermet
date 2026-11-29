-- Allows rows that purge everything (kind = 'everything') in the purge queue table (plan 7.4, D38; 2026-11-18).
-- SQLite cannot change a CHECK constraint, so the table is recreated and the rows are copied.
-- D1 does not allow transactions (BEGIN) in SQL, so the old table is renamed first. If an external tool tries to write
-- during the rebuild, it gets an error only while the table is missing (nothing is silently lost; the tool can retry together with its data update).
-- The copy assigns new ids (so they do not clash with rows that reached the new table after the rename).
-- To apply: npx wrangler d1 execute hermet-shop-catalog --remote --file db/migrate-2026-11-18-purge-queue-everything.sql
ALTER TABLE hermet_purge_queue RENAME TO hermet_purge_queue_old;
CREATE TABLE hermet_purge_queue (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  kind TEXT NOT NULL CHECK (kind IN ('page', 'tag', 'prefix', 'everything')),
  value TEXT NOT NULL,
  created INTEGER NOT NULL DEFAULT (unixepoch())
);
INSERT INTO hermet_purge_queue (kind, value, created) SELECT kind, value, created FROM hermet_purge_queue_old ORDER BY id;
DROP TABLE hermet_purge_queue_old;
