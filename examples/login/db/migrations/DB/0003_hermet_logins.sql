-- The tables of Hermet's login requests (hermet::LOGIN_TABLES_SQL). A request is there from the moment its code is
-- sent until the code is used or removed after wrong codes. One that expired can no longer be answered; its row (with
-- the address) is removed when the next code is asked for, and at each scheduled run. `id` is the SHA-256 of the ID
-- in the browser's cookie; `mac` is an HMAC of the code under the Worker's secret, not the code.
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
