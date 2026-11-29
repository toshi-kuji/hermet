// Checks redirecting by user preference before the cache (plan 5.7, D30).
//  1. A guest who opens /products is not redirected
//  2. A user who chose "Show only in-stock products by default" gets a 302 from /products to /products/in-stock
//  3. Setting it back to "all" stops the redirect
//  4. The 302 is not cached (cache-control: no-store). The target shows only in-stock products
//  5. Guests cannot save the setting (401). Values other than the allowed ones are refused (400)
//  6. Escape hatch: the full list's dedicated path (/products/all) is shown as is even to users redirected by their setting (plan 5.7, D30)
// The setting is stored in the session (KV). A KV write is readable at once in the data center that wrote it, but other data centers
// can take about 60 seconds. In production, the test waits up to 60 seconds for the redirect to start (and stop) and prints how long it took.
//
// Usage: node tests/redirect.cjs [http://127.0.0.1:8788]
const { execFileSync } = require("child_process");

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");

function curl(args) {
  const out = execFileSync("curl", ["-sS", "-i", "-H", "accept-encoding: identity", ...args], { encoding: "utf8" })
    .replace(/^HTTP\/[\d.]+ 200 Connection established\r\n(?:.*\r\n)*?\r\n/i, "");
  const at = out.indexOf("\r\n\r\n");
  const head = out.slice(0, at);
  const header = (name) => (head.match(new RegExp(`^${name}: (.*)$`, "im")) || [])[1]?.trim();
  return { status: Number(head.split(" ")[1]), location: header("location"), cacheControl: header("cache-control"), setCookie: header("set-cookie"), html: out.slice(at + 4) };
}
const post = (path, body, cookie) =>
  curl(["-X", "POST", base + path, "-H", "content-type: application/x-www-form-urlencoded", "-H", "sec-fetch-site: same-origin", ...(cookie ? ["-H", `cookie: ${cookie}`] : []), "--data", body]);
const get = (path, cookie) => curl([base + path, ...(cookie ? ["-H", `cookie: ${cookie}`] : [])]);
const sleep = (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);

const checks = [];
const check = (name, pass, detail) => { checks.push(pass); console.log(`${pass ? "OK  " : "NG  "} ${name}${detail ? "  " + JSON.stringify(detail) : ""}`); };
// Poll every 2 seconds, for up to 60 seconds, until the condition holds
const until = (f) => { const t = Date.now(); let r; for (let i = 0; i < 31; i++) { r = f(); if (r.ok) break; sleep(2000); } return { ...r, waited: Math.round((Date.now() - t) / 1000) }; };

const guest = get("/products");
check("A guest who opens /products is not redirected", guest.status === 200 && guest.html.includes("<h1>Products</h1>"), { status: guest.status });

const guestSet = post("/settings/list", "list=in-stock");
check("Guests cannot save the setting (401)", guestSet.status === 401, { status: guestSet.status });

const login = post("/login", `name=redirect${Date.now() % 100000}&next=%2Fabout`);
const cookie = (login.setCookie || "").split(";")[0];
check("Can log in", cookie.startsWith("__Host-hermet-session="));

const bad = post("/settings/list", "list=/evil", cookie);
check("Settings other than the allowed values are refused (400)", bad.status === 400, { status: bad.status });

const before = get("/products", cookie);
check("No redirect before the setting is saved", before.status === 200, { status: before.status });

const saved = post("/settings/list", "list=in-stock", cookie);
check("Saving the setting returns 303 to /products", saved.status === 303 && saved.location === "/products", { status: saved.status, location: saved.location });

const sent = until(() => { const r = get("/products", cookie); return { ok: r.status === 302, r }; });
check("A user who chose in-stock products only gets a 302 to /products/in-stock", sent.ok && sent.r.location === "/products/in-stock", { waited: sent.waited, status: sent.r.status, location: sent.r.location });
check("The 302 is not cached (no-store)", sent.r.cacheControl === "no-store", { cacheControl: sent.r.cacheControl });

const inStock = get("/products/in-stock", cookie);
const ids = [...inStock.html.matchAll(/href="\/products\/(\d+)"/g)].map((m) => m[1]);
check("The target shows only in-stock products (4 and 6 are not shown)", inStock.status === 200 && ids.length > 0 && !ids.includes("4") && !ids.includes("6"), { ids });

// Escape hatch: the full list's dedicated path (/products/all) is shown as is even to users redirected by their setting (plan 5.7, D30)
const all = get("/products/all", cookie);
// The product name class becomes name_<hash> (plan 11.1, D39)
const countItems = (html) => (html.match(/<li>\s*<a class="name_[0-9a-f]{6}"/g) || []).length;
const allItems = countItems(all.html);
// Compare the count with /products as opened by a guest (not redirected), so it does not depend on how much product data there is
const guestItems = countItems(get("/products").html);
check("Users redirected by their setting are not redirected at /products/all and see the full list", all.status === 200 && allItems > 0 && allItems === guestItems, { status: all.status, items: allItems, guestItems });
const links = inStock.html.includes('href="/products/all"');
check("The in-stock list links to all products (/products/all)", links);

const other = get("/products");
check("At the same time, a guest is not redirected (settings are per user)", other.status === 200, { status: other.status });

post("/settings/list", "list=all", cookie);
const back = until(() => { const r = get("/products", cookie); return { ok: r.status === 200, r }; });
check("Setting it back to \"all\" stops the redirect", back.ok, { waited: back.waited, status: back.r.status });

console.log(`url: ${base}`);
process.exit(checks.every(Boolean) ? 0 : 1);
