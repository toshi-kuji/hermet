-- When the cached pages of a sold-out product were last purged because someone tried to add it to the cart
-- (src/api/cart.rs). Unix seconds; 0 = never. The purge is done at most once a minute per product: one UPDATE both
-- checks and records it, so a visitor who sends the form again and again causes one purge, and no write after it.
ALTER TABLE products ADD COLUMN sold_out_purged_at INTEGER NOT NULL DEFAULT 0;
