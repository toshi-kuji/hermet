-- The tables of Hermet's login requests (hermet::LOGIN_TABLES_SQL). A request is there from the moment its code is
-- sent until the code is used, expires or is removed after wrong codes. `id` is the SHA-256 of the ID in the browser's
-- cookie; `mac` is an HMAC of the code under the Worker's secret, not the code.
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
