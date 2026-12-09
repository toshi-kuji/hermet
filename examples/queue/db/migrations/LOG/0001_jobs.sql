-- One row per job: what kind it is, where it stands, and how many times the queue delivered it.
-- AUTOINCREMENT: a number is never given twice, so a message that arrives after its row was removed finds no row,
-- and not a newer job that took the number.
CREATE TABLE jobs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  kind TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'queued',
  deliveries INTEGER NOT NULL DEFAULT 0
);
