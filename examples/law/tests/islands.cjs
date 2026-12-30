// Server Islands wired in the templates (hermet::template!(…, islands { … }); 2026-11-26), in a running Worker: each
// page gets its own Islands and its layout's, each exactly once, for a guest and for a logged-in reader.
//  - an article (/law/kenpo/1): header (the layout's) and favorite (the article page's)
//  - a law's contents (/law/kenpo): header and my-favorites (the contents page's)
//  - the list of laws and the login page: header only
// framed must put the page in the layout with .layout: with .map, only the layout's Islands would be wired, the page's
// placeholder would have no Island, and the article would not be served.
//
// Usage: with hermet dev --port 8789 running in the site folder (and db/law-kenpo.sql loaded with hermet dev d1 DB --file),
//   node tests/islands.cjs [http://127.0.0.1:8789]
const base = (process.argv[2] || "http://127.0.0.1:8789").replace(/\/$/, "");

(async () => {
  // An unfamiliar verb must never start the page or its Islands, or dispatch a GET API.
  const assert = require("node:assert/strict");
  for (const method of ["QUERY", "PROPFIND"]) {
    for (const [path, allow] of [
      ["/law/kenpo/1", "GET, HEAD"],
      ["/api/plan", "GET, HEAD"],
      ["/audio-shared/kenpo/1", "GET, HEAD"],
      ["/logout", "POST"],
      ["/login", "GET, HEAD, POST"],
      ["/missing-route", null],
    ]) {
      const res = await fetch(base + path, { method, headers: { "sec-fetch-site": "same-origin" }, redirect: "manual" });
      assert.equal(res.status, allow ? 405 : 404, method + " " + path);
      assert.equal(res.headers.get("allow"), allow, method + " " + path);
      assert.doesNotMatch(await res.text(), /<hermet-patch/);
    }
  }
  const badLogin = await fetch(base + "/login", { method: "POST", redirect: "manual", headers: { origin: base, "content-type": "application/x-www-form-urlencoded", "accept-encoding": "identity" }, body: "name=%E5%B1%B1%E7%94%B0&next=%2Flaw%2Fkenpo%2F7" });
  const badLoginBody = await badLogin.text();
  const login = await fetch(base + "/login", { method: "POST", redirect: "manual", headers: { origin: base, "content-type": "application/x-www-form-urlencoded" }, body: "name=islands&next=%2Flaws" });
  const cookie = (login.headers.get("set-cookie") || "").split(";")[0];
  const pages = { "/law/kenpo/1": { header: 1, favorite: 1 }, "/law/kenpo": { header: 1, "my-favorites": 1 }, "/laws": { header: 1 }, "/login": { header: 1 } };
  const seen = [];
  for (const [who, c] of [["guest", null], ["reader", cookie]]) {
    for (const [path, expected] of Object.entries(pages)) {
      const res = await fetch(base + path, { headers: { ...(c ? { cookie: c } : {}), "accept-encoding": "identity" }, redirect: "manual" });
      const body = await res.text();
      const patches = {};
      for (const m of body.matchAll(/<hermet-patch for="([^"]+)"/g)) patches[m[1]] = (patches[m[1]] || 0) + 1;
      seen.push({ who, path, status: res.status, patches, expected, favorite: path === "/law/kenpo/1" ? (body.match(/<hermet-patch for="favorite"[^>]*>([\s\S]*?)<hermet-end>/) || [])[1]?.replace(/\s+/g, " ").trim().slice(0, 80) : undefined });
    }
  }
  const same = (a, b) => JSON.stringify(Object.entries(a).sort()) === JSON.stringify(Object.entries(b).sort());
  const article = seen.filter((s) => s.path === "/law/kenpo/1");
  const checks = [
    ["invalid login name: 422 with format guidance, preserved next, and no session cookie", badLogin.status === 422 && !badLogin.headers.get("set-cookie") && badLoginBody.includes('aria-invalid="true"') && badLoginBody.includes('id="login-name-error"') && badLoginBody.includes("1 to 32 ASCII") && badLoginBody.includes('name="next" value="/law/kenpo/7"')],
    ["logged in: the login worked", cookie.startsWith("__Host-")],
    ["an article: header and favorite once each, and nothing else (guest and reader)", article.every((s) => s.status === 200 && same(s.patches, s.expected))],
    ["an article: the favorite Island asks a guest to log in, and shows a reader the toggle", /Log in/i.test(article[0].favorite || "") && /favorites/i.test(article[1].favorite || "") && !/Log in/i.test(article[1].favorite || "")],
    ["a law's contents: header and my-favorites once each, and nothing else", seen.filter((s) => s.path === "/law/kenpo").every((s) => s.status === 200 && same(s.patches, s.expected))],
    ["the list of laws and the login page: the header only", seen.filter((s) => s.path === "/laws" || s.path === "/login").every((s) => s.status === 200 && same(s.patches, s.expected))],
  ];
  let ng = 0;
  for (const [name, ok] of checks) {
    if (!ok) ng++;
    console.log(`${ok ? "OK  " : "NG  "} ${name}`);
  }
  for (const s of seen) console.log(JSON.stringify({ who: s.who, path: s.path, status: s.status, patches: s.patches, favorite: s.favorite }));
  process.exit(ng ? 1 : 0);
})();
