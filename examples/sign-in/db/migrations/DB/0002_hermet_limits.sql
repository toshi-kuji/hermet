-- The table of Hermet's exact limit (hermet::LIMITS_TABLE_SQL). The sign-in flow counts in it: the codes sent to an
-- address, and the wrong codes for an address and for a client, in each hour. `key` holds the SHA-256 of the key.
CREATE TABLE hermet_limits (
  period INTEGER NOT NULL,
  window INTEGER NOT NULL,
  key TEXT NOT NULL,
  count INTEGER NOT NULL,
  PRIMARY KEY (period, window, key)
);
