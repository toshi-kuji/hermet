-- User data of the sample shop (carts, recent views): tables of the shop's one database, next to the products.
-- The site reads and writes them only through Deps (forms, the API, Server Islands). Hermet does not keep a page's load
-- from naming them: a load gets no session and may only SELECT, and which tables it reads is the site's to get right
-- (no load of this site reads these; plan chapter 13).
CREATE TABLE IF NOT EXISTS cart_items (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id TEXT NOT NULL,
  product_id TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS cart_items_user ON cart_items (user_id, seq);

-- Recently viewed products (a per-user part for measurement V12). One row is written each time a product page is opened.
CREATE TABLE IF NOT EXISTS recent_views (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id TEXT NOT NULL,
  product_id TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS recent_views_user ON recent_views (user_id, seq);
