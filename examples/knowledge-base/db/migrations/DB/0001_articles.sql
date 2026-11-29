-- Published articles (shared data). Pages and the search API only read this table; in stage 2 a scheduled job copies
-- approved posts into it.
CREATE TABLE articles (
  slug TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  summary TEXT NOT NULL,
  body TEXT NOT NULL,
  author TEXT NOT NULL,
  tags TEXT NOT NULL DEFAULT '',
  published_at TEXT NOT NULL
);
CREATE INDEX articles_by_date ON articles (published_at);
