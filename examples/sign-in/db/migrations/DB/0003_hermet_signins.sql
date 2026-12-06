-- The tables of Hermet's sign-in requests (hermet::SIGN_IN_TABLES_SQL). A request is there from the moment its code is
-- sent until the code is used, expires or is removed after wrong codes. `id` is the SHA-256 of the ID in the browser's
-- cookie; `mac` is an HMAC of the code under the Worker's secret, not the code.
CREATE TABLE hermet_signins (
  id TEXT PRIMARY KEY,
  address TEXT NOT NULL,
  expires INTEGER NOT NULL,
  tries INTEGER NOT NULL,
  next TEXT
);
CREATE TABLE hermet_signin_answers (
  signin TEXT NOT NULL,
  kind TEXT NOT NULL,
  mac TEXT NOT NULL,
  PRIMARY KEY (signin, kind)
);
