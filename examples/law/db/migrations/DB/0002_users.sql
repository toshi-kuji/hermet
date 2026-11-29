-- User data (favorite articles, subscriptions, webhook records): tables of the site's one database, next to the statutes.
-- The site reads and writes them only from Deps. Hermet does not keep a page's load from naming them: a load gets no
-- session and may only SELECT, and which tables it reads is the site's to get right (no load of this site reads these;
-- plan chapter 13)
CREATE TABLE IF NOT EXISTS favorites (
  user_id TEXT NOT NULL,
  slug TEXT NOT NULL,
  num TEXT NOT NULL,
  added_at INTEGER NOT NULL,
  PRIMARY KEY (user_id, slug, num)
);

-- Webhook example (plan 12.1, D33). IDs of received events, and each user's plan.
-- Recording the event and updating the plan commit in the same transaction (batch) (src/api/billing.rs)
CREATE TABLE IF NOT EXISTS webhook_events (
  id TEXT PRIMARY KEY,
  received_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS plans (
  user_id TEXT PRIMARY KEY,
  plan TEXT NOT NULL,
  event_created INTEGER NOT NULL
);

-- More of the webhook example (2026-11-20). A fake payment provider (where the current state is re-fetched from) and a per-subscription "in progress" lock
CREATE TABLE IF NOT EXISTS provider_state (
  user_id TEXT PRIMARY KEY,
  plan TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS webhook_locks (
  key TEXT PRIMARY KEY,
  token TEXT NOT NULL,
  until INTEGER NOT NULL
);

-- More of the webhook example (2026-11-20, second round): state is kept per subscription. Entitlements are decided at read time from the user's active subscriptions
-- (when a resubscription changes the subscription ID, one row per user would let a late cancellation of the old subscription remove the new subscription's entitlement)
CREATE TABLE IF NOT EXISTS provider_subscriptions (
  subscription_id TEXT PRIMARY KEY,
  user_id TEXT NOT NULL,
  status TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS subscriptions (
  subscription_id TEXT PRIMARY KEY,
  user_id TEXT NOT NULL,
  status TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS subscriptions_user ON subscriptions (user_id);
