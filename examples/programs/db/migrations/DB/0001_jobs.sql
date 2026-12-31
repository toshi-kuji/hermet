-- The keys of the customers who may call /api/jobs: the SHA-256 of each key, and not the key.
CREATE TABLE api_keys (
  hash TEXT PRIMARY KEY,
  customer TEXT NOT NULL
);
-- The jobs. A customer who sends one again under the same idempotency key gets the answer of the first
CREATE TABLE jobs (
  customer TEXT NOT NULL,
  idempotency_key TEXT NOT NULL,
  text TEXT NOT NULL,
  PRIMARY KEY (customer, idempotency_key)
);
-- Two customers to try it with. Their keys are in tests/local.mjs: a site makes a key of 32 random bytes, shows it to the
-- customer once and stores its hash
INSERT INTO api_keys (hash, customer) VALUES
  ('e1f3f2df0c0a1ba17140100938063d5bb7ba233e1e1139fde1518e0ffa469728', 'ann'),
  ('3b4b1fa6e278b53c7dd5c2731f0c0a5e126914c53aa984e2ec5e1395e0685de5', 'ben');
