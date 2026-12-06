-- The table of Hermet's exact limit (Limit::exact, hermet::LIMITS_TABLE_SQL): one row per window and key that was used.
-- `key` holds the SHA-256 of the key, not the key. The form's handler counts the emails of each hour in it
-- (src/contact.rs), in place of the table the sample kept by itself until now (`sends`, 0001). That table is left in
-- place: a Worker deployed before this migration still counts in it, and so does one you roll back to.
CREATE TABLE hermet_limits (
  period INTEGER NOT NULL,
  window INTEGER NOT NULL,
  key TEXT NOT NULL,
  count INTEGER NOT NULL,
  PRIMARY KEY (period, window, key)
);
