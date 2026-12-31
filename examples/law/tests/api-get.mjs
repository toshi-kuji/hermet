// A read-only GET API (Api::get; plan 12.1, D32 stage 1). GET /api/favorites?slug=kenpo
//  1. Guests get 401. A logged-in user gets the numbers of their favorite articles as JSON
//  2. Response headers: Cache-Control: private, no-store, nosniff, application/json. No Set-Cookie and no Shared Renderer cache marker
//  3. Not cached: a read right after changing favorites shows the change at once
//  4. Same origin only: 403 if Sec-Fetch-Site is same-site or cross-site, or if Origin is another site. Opening from the address bar (none) passes
//  5. In a real browser, a page on another origin calling with cookies gets no content (403)
//  6. 400 without slug or with a broken query. POST is 405 (Allow: GET, HEAD). HEAD is judged the same way, without a body
//
// Usage: node tests/api-get.mjs [http://127.0.0.1:8789]
import { execFileSync } from "node:child_process";
import http from "node:http";
import * as playwright from "../../../scripts/playwright.mjs";
const browserName = process.env.HERMET_BROWSER || "chromium";
const browserType = playwright[browserName];
const base = (process.argv[2] || "http://127.0.0.1:8789").replace(/\/$/, "");
const api = base + "/api/favorites?slug=kenpo";

// Sends one request with curl and returns the status code, headers (lowercase names) and body
function curl(url, args = []) {
  const out = execFileSync("curl", ["-sS", "-i", "--max-time", "20", ...args, url], { encoding: "utf8" });
  const blocks = out.split(/\r?\n\r?\n/);
  // Through a proxy, the proxy's "200 Connection established" comes first, so skip it
  while (blocks.length > 1 && /^HTTP\/\S+ (200 Connection established|1\d\d)/i.test(blocks[0])) blocks.shift();
  const [head, ...rest] = blocks;
  const lines = head.split(/\r?\n/);
  const status = Number(lines[0].split(" ")[1]);
  const headers = {};
  for (const l of lines.slice(1)) { const i = l.indexOf(":"); if (i > 0) headers[l.slice(0, i).trim().toLowerCase()] = l.slice(i + 1).trim(); }
  return { status, headers, body: rest.join("\n\n") };
}

(async () => {
  const local = base.startsWith("http://127.0.0.1");
  const proxy = !local && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY } : undefined;
  const browser = await browserType.launch(proxy ? { proxy } : {});
  const context = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
  if (local) await context.setExtraHTTPHeaders({ "accept-encoding": "identity" });
  const page = await context.newPage();
  const results = [];
  const check = (label, ok, detail) => { results.push(ok); console.log(`${ok ? "OK  " : "NG  " } ${label}${detail ? "  " + JSON.stringify(detail) : ""}`); };
  // Call with fetch() from inside the page (the browser adds Sec-Fetch-Site: same-origin and the cookie)
  const fetchIn = (url) => page.evaluate(async (u) => {
    const r = await fetch(u);
    const h = {};
    r.headers.forEach((v, k) => { h[k] = v; });
    return { status: r.status, headers: h, body: await r.text() };
  }, url);
  const headersOk = (h) => h["cache-control"] === "private, no-store" && h["x-content-type-options"] === "nosniff" && !h["set-cookie"] && !h["x-hermet-shared-renderer-cache"];

  // 1: guest
  await page.goto(base + "/law/kenpo/7");
  const guest = await fetchIn(api);
  check("guest gets 401 (Cache-Control: private, no-store)", guest.status === 401 && guest.headers["cache-control"] === "private, no-store", { status: guest.status, cc: guest.headers["cache-control"] });

  // Log in and add Article 7 to favorites
  const user = `api-${Date.now().toString(36)}`;
  await page.goto(base + "/login?next=/law/kenpo/7");
  await page.fill('input[name="name"]', user);
  await Promise.all([page.waitForURL((u) => u.pathname === "/law/kenpo/7"), page.click('form[action="/login"] button[type="submit"]')]);
  const before = await fetchIn(api);
  check("logged-in user: no favorites yet, so an empty list", before.status === 200 && JSON.stringify(JSON.parse(before.body)) === '{"slug":"kenpo","nums":[]}', { status: before.status, body: before.body });
  check("response headers: private, no-store, nosniff, no Set-Cookie, no Shared Renderer cache marker", headersOk(before.headers), before.headers);
  check("Content-Type is application/json", before.headers["content-type"] === "application/json", { ct: before.headers["content-type"] });
  const toggle = page.locator('[data-island="favorite"] form');
  await toggle.waitFor({ timeout: 10000 });
  await Promise.all([page.waitForURL((u) => u.pathname === "/law/kenpo/7"), toggle.locator("button").click()]);
  // 3: read right after the change
  const after = await fetchIn(api);
  check("a read right after adding the favorite shows it at once (not cached)", after.status === 200 && JSON.parse(after.body).nums.join() === "7", { body: after.body });
  // Clean up: remove it
  await toggle.waitFor({ timeout: 10000 });
  await Promise.all([page.waitForURL((u) => u.pathname === "/law/kenpo/7"), page.locator('[data-island="favorite"] form button').click()]);
  const cleared = await fetchIn(api);
  check("a read right after removing it is empty again", JSON.parse(cleared.body).nums.length === 0, { body: cleared.body });

  // 4: send with curl with different headers (the cookie is the logged-in user's; calls from elsewhere must not get the content)
  const cookies = (await context.cookies()).map((c) => `${c.name}=${c.value}`).join("; ");
  const withCookie = ["-H", `cookie: ${cookies}`, ...(local ? [] : ["--proxy", process.env.HTTPS_PROXY])];
  for (const [label, args, want] of [
    ["Sec-Fetch-Site: cross-site is 403", ["-H", "sec-fetch-site: cross-site"], 403],
    ["Sec-Fetch-Site: same-site (another origin on the same site) is also 403", ["-H", "sec-fetch-site: same-site"], 403],
    ["no Sec-Fetch-Site and Origin from another site is 403", ["-H", "origin: https://evil.example"], 403],
    ["Sec-Fetch-Site: none (opened from the address bar) passes", ["-H", "sec-fetch-site: none"], 200],
    ["Sec-Fetch-Site: same-origin passes", ["-H", "sec-fetch-site: same-origin"], 200],
  ]) {
    const r = curl(api, [...withCookie, ...args]);
    check(label, r.status === want && r.headers["cache-control"] === "private, no-store" && (want === 403 ? !r.body.includes("nums") : true), { status: r.status, cc: r.headers["cache-control"] });
  }

  // 5: in a real browser, call with cookies from a page on another origin (localhost on another port)
  const evil = http.createServer((q, s) => { s.writeHead(200, { "content-type": "text/html" }); s.end("<!doctype html><title>evil</title>"); });
  await new Promise((r) => evil.listen(0, "127.0.0.1", r));
  const evilPage = await context.newPage();
  await evilPage.goto(`http://localhost:${evil.address().port}/`);
  const seen = [];
  context.on("response", (r) => { if (r.url().startsWith(base + "/api/favorites")) seen.push(r.status()); });
  const cross = await evilPage.evaluate(async (u) => {
    try { const r = await fetch(u, { mode: "no-cors", credentials: "include" }); return { type: r.type }; } catch (e) { return { error: String(e) }; }
  }, api);
  await evilPage.waitForTimeout(500);
  evil.close();
  check("a call with cookies from a page on another origin is refused by the Gate with 403", seen.length > 0 && seen.every((s) => s === 403), { seen, cross });

  // 6: others
  const sameOrigin = [...withCookie, "-H", "sec-fetch-site: same-origin"];
  check("400 without slug", curl(base + "/api/favorites", sameOrigin).status === 400);
  check("400 with a broken query", curl(base + "/api/favorites?slug=%E3", sameOrigin).status === 400);
  const post = curl(base + "/api/favorites", [...sameOrigin, "-X", "POST", "-H", "content-type: application/json", "--data", "{}"]);
  check("POST is 405 (Allow: GET, HEAD)", post.status === 405 && post.headers["allow"] === "GET, HEAD", { status: post.status, allow: post.headers["allow"] });
  // The Allow header of a 405 is built from the routes of that path (fixed on 2026-11-20 after review; before, it was missing on e.g. a PUT to a form or a POST API)
  // Redirect targets (separated on 2026-11-20 after review): normal entry points allow same-site paths only. External targets only through the explicit entry point
  const postForm = (p, data) => curl(base + p, ["-H", "sec-fetch-site: same-origin", "-X", "POST", "-H", "content-type: application/x-www-form-urlencoded", "--data", data]);
  const nexts = { "https://evil.example/": "/laws", "//evil.example/": "/laws", "/%5Cevil": "/%5Cevil", "/law/kenpo/9": "/law/kenpo/9", "/日本語": "/laws", "/a b": "/laws" };
  const got = {};
  for (const [next, want] of Object.entries(nexts)) { const r = postForm("/login", `name=redir${Date.now().toString(36)}&next=${encodeURIComponent(next)}`); got[next] = [r.status, r.headers["location"], want]; }
  check("login next: external URLs, //host, non-ASCII and spaces go to the default /laws (not 500). Same-site paths are kept", Object.values(got).every(([s, loc, want]) => s === 303 && loc === want), got);
  const ext = postForm("/checks/go-external", "a=1");
  check("the explicit external entry point (Redirect::external) is a 303 to the https target written in the code", ext.status === 303 && ext.headers["location"] === "https://hermet-shop-step1.zushi323.workers.dev/products?from=law", { status: ext.status, location: ext.headers["location"] });
  const put = (p) => curl(base + p, [...sameOrigin, "-X", "PUT", "-H", "content-type: application/x-www-form-urlencoded", "--data", "a=1"]);
  const pLogin = put("/login"), pHook = put("/webhooks/demo"), pToggle = put("/favorites/toggle");
  check("Allow on a PUT 405: /login (page and form) is GET, HEAD, POST; the webhook is POST; a form-only path is POST", pLogin.status === 405 && pLogin.headers["allow"] === "GET, HEAD, POST" && pHook.status === 405 && pHook.headers["allow"] === "POST" && pToggle.status === 405 && pToggle.headers["allow"] === "POST", { login: [pLogin.status, pLogin.headers["allow"]], hook: [pHook.status, pHook.headers["allow"]], toggle: [pToggle.status, pToggle.headers["allow"]] });
  const head = curl(api, [...sameOrigin, "-I"]);
  check("HEAD is 200 with the same headers and no body", head.status === 200 && head.headers["cache-control"] === "private, no-store" && head.headers["content-type"] === "application/json" && head.body.trim() === "", { status: head.status });
  const headCross = curl(api, [...withCookie, "-I", "-H", "sec-fetch-site: cross-site"]);
  check("HEAD from elsewhere is 403 too", headCross.status === 403, { status: headCross.status });
  // The webhook signing secret (set; the webhook tests pass with it) cannot be read from a normal handler's Bindings
  const sec = curl(base + "/checks/webhook-secret", sameOrigin);
  let secBody = null;
  try { secBody = JSON.parse(sec.body); } catch {}
  check("the webhook signing secret cannot be read from a handler's Bindings (neither as secret nor as var)", sec.status === 200 && secBody && secBody.secret === false && secBody.var === false, { status: sec.status, body: secBody });

  await browser.close();
  console.log(`url: ${base}  browser: ${browserName}`);
  process.exit(results.every(Boolean) ? 0 : 1);
})().catch((e) => { console.error(e); process.exit(2); });
