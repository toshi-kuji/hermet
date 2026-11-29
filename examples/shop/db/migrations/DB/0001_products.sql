-- Products of the sample shop: the same for everyone; only the administrator changes them (plan chapter 13).
-- A table of the shop's one database. Applied with `hermet d1 migrate DB` (README.md); for a local run, see README.md.
CREATE TABLE products (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  description TEXT NOT NULL,
  price INTEGER NOT NULL,
  in_stock INTEGER NOT NULL,
  is_new INTEGER NOT NULL,
  sort INTEGER NOT NULL,
  -- Product details as converted HTML (trusted HTML; Hermet checks it against the allowlist when reading it; plan 10.3, D29)
  details_html TEXT NOT NULL DEFAULT ''
);

-- The purge queue (Hermet reads and writes it; plan 7.4, D38). External tools write "what to purge" in the same transaction as their data update:
--   INSERT INTO hermet_purge_queue (kind, value) VALUES ('page', '/products/1');   -- kind is page, tag, prefix, or everything (with an empty value)
CREATE TABLE IF NOT EXISTS hermet_purge_queue (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  kind TEXT NOT NULL CHECK (kind IN ('page', 'tag', 'prefix', 'everything')),
  value TEXT NOT NULL,
  created INTEGER NOT NULL DEFAULT (unixepoch())
);
