CREATE TABLE photos (
  id TEXT PRIMARY KEY,
  caption TEXT NOT NULL UNIQUE,
  type TEXT NOT NULL,
  added INTEGER NOT NULL DEFAULT (unixepoch())
);
