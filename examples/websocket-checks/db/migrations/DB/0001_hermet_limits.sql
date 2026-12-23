-- The table of Hermet's exact limit (hermet::LIMITS_TABLE_SQL): the routes under /limited/exact/ count in it
CREATE TABLE hermet_limits (
  period INTEGER NOT NULL,
  window INTEGER NOT NULL,
  key TEXT NOT NULL,
  count INTEGER NOT NULL,
  PRIMARY KEY (period, window, key)
);
