-- The members of the site: one row per address that has logged in. `id` is what a session names the member by.
CREATE TABLE members (
  id INTEGER PRIMARY KEY,
  address TEXT NOT NULL UNIQUE,
  joined INTEGER NOT NULL
);
