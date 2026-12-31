// Server Islands wired in a template (hermet::template!(…, islands { … }); 2026-11-26), in a running Worker,
// for a logged-in member. For each page it counts each Island's fragment in the response, and the inserts the recent Island
// makes (the sequence of recent_views, read with hermet dev d1) before and after the request:
//  1. The product page (public and members-only routes) runs header (the layout's), cart, recommend and recent (the
//     page's) once each, and recent writes one row per view
//  2. Other pages do not run recent (no fragment, no row); every framed page gets the layout's header once
//  3. /checks/island-twice/1 (VIP only) gets "recent" twice, from two documents composed with .map(first).map(second) that
//     both wire it: a guest gets the login page (302), a regular member 403,
//     a VIP 500 with no fragment and no row (recent never ran); the product page is still served to the VIP.
//     The route is only in the local-checks build. Which build is running is given, not guessed from the answers: with
//     BUILD=local-checks the route must give 302 / 403 / 500 with nothing written; with BUILD=default (the default, as in
//     production) it must be a 404 for everyone. So a route that went missing from the local-checks build, or one that got into
//     the default build, fails. The rows are counted in the local D1 of the running hermet dev: the mode HERMET_DEV_MODE if
//     given, else BUILD (the first CI step serves the default build, so BUILD=local-checks there is a wrong expectation that
//     must end in NG lines, not in "no hermet dev is running")
//
// Usage: with hermet dev --port 8788 running in the site folder (hermet on PATH),
//   node tests/islands.mjs [http://127.0.0.1:8788]                  (BUILD=default)
// The local-checks build:
//   hermet dev --mode local-checks --port 8788
//   BUILD=local-checks node tests/islands.mjs

import { openStore } from "./store.mjs";

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");
// The build that is running (its mode), given by whoever runs the test: it decides what part 3 expects and which hermet dev's D1 is read
const build = process.env.BUILD || "default";
if (!["default", "local-checks"].includes(build)) {
  console.error(`BUILD must be default or local-checks, not ${build}`);
  process.exit(2);
}
const store = openStore(base, process.env.HERMET_DEV_MODE || build);
// The row count can stay the same when a repeated or older view is removed.
const sequence = () => store.count("SELECT coalesce(max(seq), 0) AS n FROM recent_views");

(async () => {
  const badLogin = await fetch(base + "/login", { method: "POST", redirect: "manual", headers: { origin: base, "content-type": "application/x-www-form-urlencoded", "accept-encoding": "identity" }, body: "name=bad+name&next=%2Fproducts" });
  const badLoginBody = await badLogin.text();
  const user = store.local ? `islands-${Date.now().toString(36)}` : "alice";
  const login = await fetch(base + "/login", { method: "POST", redirect: "manual", headers: { origin: base, "content-type": "application/x-www-form-urlencoded" }, body: `name=${user}&next=%2Fproducts` });
  const cookie = login.headers.get("set-cookie").split(";")[0];
  // The local catalog has six products. Seed an older, repeated view of a seventh to exercise eviction.
  if (store.local) store.count(`INSERT INTO recent_views (user_id, product_id) VALUES ('${user}', '7'), ('${user}', '7') RETURNING seq AS n`);
  const seen = [];
  for (const path of ["/products/1", "/members/products/2", "/products/3", "/about", "/cart", "/products", "/members"]) {
    const before = sequence();
    const res = await fetch(base + path, { headers: { cookie, "accept-encoding": "identity" }, redirect: "manual" });
    const body = await res.text();
    const patches = {};
    for (const m of body.matchAll(/<hermet-patch for="([^"]+)"/g)) patches[m[1]] = (patches[m[1]] || 0) + 1;
    seen.push({ path, status: res.status, patches, recentRows: sequence() - before });
  }
  // The page with "recent" registered twice, as a guest, a regular member (not allowed) and a VIP (allowed)
  const vipLogin = await fetch(base + "/login", { method: "POST", redirect: "manual", headers: { origin: base, "content-type": "application/x-www-form-urlencoded" }, body: "name=vip&next=%2Fproducts" });
  const vip = vipLogin.headers.get("set-cookie").split(";")[0];
  const twice = {};
  for (const [who, c] of [["guest", null], ["regular", cookie], ["vip", vip]]) {
    const before = sequence();
    const res = await fetch(base + "/checks/island-twice/1", { headers: { ...(c ? { cookie: c } : {}), "accept-encoding": "identity" }, redirect: "manual" });
    const body = await res.text();
    twice[who] = { status: res.status, location: res.headers.get("location"), fragments: (body.match(/<hermet-patch for=/g) || []).length, recentRows: sequence() - before };
  }
  const beforeVip = sequence();
  const vipProduct = await fetch(base + "/products/4", { headers: { cookie: vip, "accept-encoding": "identity" }, redirect: "manual" });
  const vipProductBody = await vipProduct.text();
  twice.vipProduct = { status: vipProduct.status, recent: vipProductBody.split('<hermet-patch for="recent"').length - 1, recentRows: sequence() - beforeVip };
  const product = seen.filter((s) => s.path.includes("/products/"));
  const others = seen.filter((s) => !s.path.includes("/products/"));
  const same = (a, b) => JSON.stringify(Object.entries(a).sort()) === JSON.stringify(Object.entries(b).sort());
  const checks = [
    ["invalid login name: 422 with format guidance, preserved next, and no session cookie", badLogin.status === 422 && !badLogin.headers.get("set-cookie") && badLoginBody.includes('aria-invalid="true"') && badLoginBody.includes('id="login-name-error"') && badLoginBody.includes("1 to 32 ASCII") && badLoginBody.includes('name="next" value="/products"')],
    ["the product page, public and members-only: header, cart, recommend and recent once each, and nothing else", product.every((s) => s.status === 200 && same(s.patches, { header: 1, cart: 1, recommend: 1, recent: 1 }))],
    ["the product page: recent ran once per view (one row each)", product.every((s) => s.recentRows === 1)],
    ["other pages: recent did not run (no fragment, no row)", others.every((s) => !s.patches.recent && s.recentRows === 0)],
    ["every framed page: the layout's header once", seen.every((s) => s.status === 200 && s.patches.header === 1)],
  ];
  // Part 3: what the given build must do with the route
  if (build === "local-checks") {
    checks.push(
      ["island-twice (local-checks build), guest: the login page (302), before the registration is looked at", twice.guest.status === 302 && (twice.guest.location || "").startsWith("/login") && twice.guest.recentRows === 0],
      ["island-twice (local-checks build), regular member (not allowed): 403", twice.regular.status === 403 && twice.regular.recentRows === 0],
      ["island-twice (local-checks build), VIP (allowed): 500, no fragment, and recent wrote nothing", twice.vip.status === 500 && twice.vip.fragments === 0 && twice.vip.recentRows === 0],
    );
  } else {
    // A missing direct page can itself return 404. Use the ID that tests/direct.mjs expects to find.
    for (const route of [
      "island-timeout", "direct/1", "direct-member", "direct-island", "plain-data",
      "context/1", "context-bundled/7", "context-member", "context-bundled-member", "context-islands/3",
    ]) {
      const response = await fetch(base + "/checks/" + route, { redirect: "manual" });
      await response.body?.cancel();
      checks.push([`/checks/${route} is absent from the default build (got ${response.status})`, response.status === 404]);
    }
    checks.push(["island-twice (default build, as in production): not there, a 404 for a guest, a regular member and a VIP, nothing written", [twice.guest, twice.regular, twice.vip].every((t) => t.status === 404 && t.fragments === 0 && t.recentRows === 0)]);
  }
  checks.push(["the product page is still served to the VIP (recent once, one row)", twice.vipProduct.status === 200 && twice.vipProduct.recent === 1 && twice.vipProduct.recentRows === 1]);
  // The regular member viewed 1, 2 and 3 above. Revisit 2, then 1. A repeated view becomes the most recent.
  if (store.local) {
    const vipBefore = store.count("SELECT count(*) AS n FROM recent_views WHERE user_id = 'vip'");
    let body;
    for (const id of [4, 5, 6, 2, 1]) {
      const res = await fetch(base + "/products/" + id, { headers: { cookie } });
      body = await res.text();
    }
    const recent = body.split('<hermet-patch for="recent"')[1]?.split("</hermet-patch>")[0] || "";
    const links = [...recent.matchAll(/href="\/products\/(\d+)"/g)].map(m => m[1]);
    checks.push(
      ["five most recent other products, newest first", links.join() === "2,6,5,4,3"],
      ["six distinct products stored, current first and seventh evicted",
        store.count(`SELECT group_concat(product_id) AS n FROM (SELECT product_id FROM recent_views WHERE user_id = '${user}' ORDER BY seq DESC)`) === "1,2,6,5,4,3"],
      ["another user's history stays intact", vipBefore > 0 && store.count("SELECT count(*) AS n FROM recent_views WHERE user_id = 'vip'") === vipBefore],
    );
  }
  let ng = 0;
  for (const [name, ok] of checks) {
    if (!ok) ng++;
    console.log(`${ok ? "OK  " : "NG  "} ${name}`);
  }
  for (const s of seen) console.log(JSON.stringify(s));
  console.log(JSON.stringify({ build, twice }));
  process.exit(ng ? 1 : 0);
})();
