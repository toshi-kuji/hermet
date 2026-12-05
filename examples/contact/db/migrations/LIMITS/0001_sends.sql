-- One row per recipient and time window: how many emails the site has sent (or reserved) to that address in that window.
-- `window` is the number of the window (Unix seconds divided by the window's length, src/contact.rs).
CREATE TABLE sends (
  recipient TEXT NOT NULL,
  window INTEGER NOT NULL,
  count INTEGER NOT NULL,
  PRIMARY KEY (recipient, window)
);
