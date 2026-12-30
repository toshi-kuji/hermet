-- One row per post: its text, where its summary stands ('waiting', 'done' or 'given up'), and how many times the model
-- was asked for it. held_until is the time (seconds since 1970) until which one attempt holds the post (src/claim.rs).
-- AUTOINCREMENT: a number is never given twice, so a message that arrives after its row was removed finds no row,
-- and not a newer post that took the number.
CREATE TABLE posts (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  text TEXT NOT NULL,
  summary TEXT,
  state TEXT NOT NULL DEFAULT 'waiting',
  asked INTEGER NOT NULL DEFAULT 0,
  held_until INTEGER NOT NULL DEFAULT 0
);
