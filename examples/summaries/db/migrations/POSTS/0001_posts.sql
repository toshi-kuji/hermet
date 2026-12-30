-- One row per post: its text, where its summary stands ('waiting', 'done' or 'given up'), and how many times the model
-- was asked for it.
-- AUTOINCREMENT: a number is never given twice, so a message that arrives after its row was removed finds no row,
-- and not a newer post that took the number.
CREATE TABLE posts (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  text TEXT NOT NULL,
  summary TEXT,
  state TEXT NOT NULL DEFAULT 'waiting',
  asked INTEGER NOT NULL DEFAULT 0
);
