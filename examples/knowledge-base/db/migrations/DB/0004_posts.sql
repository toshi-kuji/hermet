-- Each user's posts, in the same database as the articles (one database, a table per kind of data).
-- A post is submitted when its author sends the form, and published when the editor approves it: the approval form
-- writes the article and marks the post in one transaction. 'draft' is used by the sample rows only.
-- author is the session's user ID (random for a writer); author_name is the name to show.
CREATE TABLE posts (
  id INTEGER PRIMARY KEY,
  author TEXT NOT NULL,
  author_name TEXT NOT NULL DEFAULT '',
  title TEXT NOT NULL,
  summary TEXT NOT NULL DEFAULT '',
  body TEXT NOT NULL DEFAULT '',
  tags TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL CHECK (status IN ('draft', 'submitted', 'published')),
  slug TEXT,
  updated_at TEXT NOT NULL
);
CREATE INDEX posts_by_author ON posts (author, updated_at);
CREATE INDEX posts_by_status ON posts (status);
-- Two posts never get the same slug (it ends with the post's ID; this makes it a rule of the table too)
CREATE UNIQUE INDEX posts_by_slug ON posts (slug) WHERE slug IS NOT NULL;

-- An input that failed the checks, held for its author so the correction page can show it again with the reasons
-- (errors: "title:blank;body:too_long"). One row per author, replaced by the next failed input; not a post, never in
-- the CSV. Kept for an hour (at: seconds since 1970): rows past it are not read, and are removed when the next input
-- is held.
CREATE TABLE post_inputs (
  author TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  summary TEXT NOT NULL,
  body TEXT NOT NULL,
  tags TEXT NOT NULL,
  errors TEXT NOT NULL,
  at INTEGER NOT NULL
);
CREATE INDEX post_inputs_by_time ON post_inputs (at);
