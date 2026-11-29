-- The status demo's shared-data D1 (STATUS_DB): its tables. Applied with hermet d1 migrate STATUS_DB (recorded in
-- hermet_d1_migrations; a later change goes in a new numbered file, not here).

-- The last 10 runs of the weekly job. Run number n goes in slot n % 10, so the eleventh run overwrites the first.
-- Only the scheduled job writes (CronDeps::shared_d1); pages read through Shared.
CREATE TABLE IF NOT EXISTS snapshots (
  slot INTEGER PRIMARY KEY CHECK (slot BETWEEN 0 AND 9),
  run INTEGER NOT NULL UNIQUE,
  taken_at TEXT NOT NULL,
  source_updated_at TEXT NOT NULL,
  indicator TEXT NOT NULL,
  description TEXT NOT NULL
);

-- The services' states of each snapshot (the services the demo shows, in its order)
CREATE TABLE IF NOT EXISTS snapshot_services (
  slot INTEGER NOT NULL,
  position INTEGER NOT NULL,
  name TEXT NOT NULL,
  status TEXT NOT NULL,
  PRIMARY KEY (slot, position)
);

-- The purge queue (Hermet reads and writes it; App::purge_queue)
CREATE TABLE IF NOT EXISTS hermet_purge_queue (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  kind TEXT NOT NULL CHECK (kind IN ('page', 'tag', 'prefix', 'everything')),
  value TEXT NOT NULL,
  created INTEGER NOT NULL DEFAULT (unixepoch())
);
