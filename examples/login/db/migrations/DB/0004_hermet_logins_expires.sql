-- Index on hermet_logins (expires) for expiry sweep queries (from hermet::LOGIN_TABLES_SQL). Applied SQL is not
-- edited: 0003 stays as it was, and this file adds the index so existing databases upgrade cleanly.
CREATE INDEX hermet_logins_expires ON hermet_logins (expires);
