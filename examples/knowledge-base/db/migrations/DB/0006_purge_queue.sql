-- The purge queue (Hermet reads and writes it; App::purge_queue): purges that could not be done at once
CREATE TABLE IF NOT EXISTS hermet_purge_queue (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  kind TEXT NOT NULL CHECK (kind IN ('page', 'tag', 'prefix', 'everything')),
  value TEXT NOT NULL,
  created INTEGER NOT NULL DEFAULT (unixepoch())
);
