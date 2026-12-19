-- The tables of Hermet's login requests (hermet::LOGIN_TABLES_SQL)
CREATE TABLE hermet_logins (
  id TEXT PRIMARY KEY,
  address TEXT NOT NULL,
  expires INTEGER NOT NULL,
  tries INTEGER NOT NULL,
  next TEXT
);
CREATE TABLE hermet_login_answers (
  login TEXT NOT NULL,
  kind TEXT NOT NULL,
  mac TEXT NOT NULL,
  PRIMARY KEY (login, kind)
);
CREATE INDEX hermet_logins_expires ON hermet_logins (expires);
