-- The statutes: tables of the site's one database. Pages read them through Shared; only the admin writes them (SQL
-- produced by tools/egov-to-sql.cjs; db/law-kenpo.sql is that output for one statute and is loaded apart from the migrations).
CREATE TABLE IF NOT EXISTS laws (
  slug TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  law_num TEXT NOT NULL,
  revision_id TEXT NOT NULL,
  enforced TEXT NOT NULL,
  sort INTEGER NOT NULL,
  article_count INTEGER NOT NULL,
  preamble_json TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS toc (
  slug TEXT NOT NULL,
  seq INTEGER NOT NULL,
  level INTEGER NOT NULL,
  title TEXT NOT NULL,
  first_article TEXT,
  PRIMARY KEY (slug, seq)
);
CREATE TABLE IF NOT EXISTS articles (
  slug TEXT NOT NULL,
  num TEXT NOT NULL,
  seq INTEGER NOT NULL,
  title TEXT NOT NULL,
  caption TEXT NOT NULL,
  path TEXT NOT NULL,
  body_json TEXT NOT NULL,
  body_text TEXT NOT NULL,
  PRIMARY KEY (slug, num)
);
CREATE INDEX IF NOT EXISTS articles_seq ON articles (slug, seq);
