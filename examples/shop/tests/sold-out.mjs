// Adding a product that is out of stock (the page offering it was cached while it was in stock): nothing is added, and
// the form answers the usual 303 back to the product page, which says it is sold out. Before 2026-11-28 it was a bare 400.
// The JSON API answers 400, and the buy form's script then sends the form (components/buy.html).
// Uses the sample data (db/migrations/DB/0002_sample_products.sql): product 4 is out of stock, product 1 is in stock. The cart rows are counted in the
// local D1 with hermet dev d1, so this runs against hermet dev only.
//
// Usage: with hermet dev --port 8788 running in the site folder (hermet on PATH),
//   node tests/sold-out.mjs [http://127.0.0.1:8788]
import { openStore } from "./store.mjs";

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");
const user = "sold-out-check";
const store = openStore(base);
const rows = () => store.count(`SELECT count(*) AS n FROM cart_items WHERE user_id = '${user}'`);
let ng = 0;
const check = (name, ok, extra = "") => { ng += !ok; console.log((ok ? "OK  " : "NG  ") + name + (extra ? " | " + extra : "")); };
const form = (path, body, cookie) => fetch(base + path, { method: "POST", redirect: "manual", headers: { origin: base, "content-type": "application/x-www-form-urlencoded", ...(cookie ? { cookie } : {}) }, body });

(async () => {
  const login = await form("/login", `name=${user}&next=%2Fproducts`);
  const cookie = (login.headers.get("set-cookie") || "").split(";")[0];
  await form("/cart/clear", "", cookie);
  const before = rows();

  const soldOut = await form("/cart/add", "product_id=4&qty=2", cookie);
  check("the form, a product out of stock: 303 back to its page (not a 400)", soldOut.status === 303 && soldOut.headers.get("location") === "/products/4", `${soldOut.status} ${soldOut.headers.get("location")}`);
  check("nothing was added to the cart", rows() === before, `${before} -> ${rows()}`);
  const page = await (await fetch(base + "/products/4")).text();
  check("the product page says it is sold out and offers no buy form", /sold out/i.test(page) && !page.includes('action="/cart/add"'), "");

  const api = await fetch(base + "/api/cart", { method: "POST", headers: { origin: base, "content-type": "application/json", cookie }, body: JSON.stringify({ product_id: "4", qty: 1 }) });
  check("the JSON API, a product out of stock: 400 (the buy form's script then sends the form)", api.status === 400 && rows() === before, `${api.status}`);

  const unknown = await form("/cart/add", "product_id=no-such-product", cookie);
  check("a product that does not exist: still 400", unknown.status === 400, `${unknown.status}`);
  const inStock = await form("/cart/add", "product_id=1&qty=2", cookie);
  check("a product in stock: 303, and 2 rows more in the cart", inStock.status === 303 && rows() === before + 2, `${inStock.status} ${before} -> ${rows()}`);
  await form("/cart/clear", "", cookie);
  await form("/logout", "", cookie);
  console.log(ng ? `FAILED: ${ng} NG` : "passed: 0 NG");
  process.exit(ng ? 1 : 0);
})();
