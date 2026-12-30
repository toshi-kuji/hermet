-- One row for each message.
-- UNIQUE: the same message sent again finds its row. A message without a Message-ID has NULL there, and NULL equals
-- nothing, so each of those is a new row.
CREATE TABLE messages (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  recipient TEXT NOT NULL,
  sender TEXT NOT NULL,
  message_id TEXT,
  size INTEGER NOT NULL,
  state TEXT NOT NULL DEFAULT 'arriving' CHECK (state IN ('arriving', 'stored', 'read')),
  UNIQUE (recipient, sender, message_id)
);
