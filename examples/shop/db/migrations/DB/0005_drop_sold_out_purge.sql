-- The column of 0004 is not used any more: the cart form no longer purges (src/api/cart.rs says why), so there is no
-- purge of its to limit. Applied SQL is not edited: 0004 stays, and this file takes the column away again.
ALTER TABLE products DROP COLUMN sold_out_purged_at;
