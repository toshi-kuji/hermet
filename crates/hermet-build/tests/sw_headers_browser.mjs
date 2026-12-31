// The headers of what the Service Worker stores (src/service_worker/sw.js) are the headers the server sends now, even
// when the browser's HTTP cache holds the same URL and bytes from an earlier deploy (Issue #292).
//
// The real sw.js runs in Chromium against a small server of this test, through four deploys of a site with two pages
// and three files whose URL carries a hash. The server answers as Cloudflare's Static Assets does: an ETag made from
// the contents, 304 to a request that carries it, and the headers of the current deploy on both. A hashed file is
// served with `Cache-Control: public, max-age=31536000, immutable`, so the browser keeps it fresh in its HTTP cache.
//
//  1. Deploy 1: headers H1 on every file (x-headers: one, x-removed: yes). The page loads /a.js and /font.js.
//  2. Deploy 2: /a.js is gone, the page loads /b.js, and the headers are H2 (x-headers: two, no x-removed). The page
//     /other/ changes only its headers, so its version changes and its HTML does not. The new version takes over and
//     deletes the cache of deploy 1.
//  3. Deploy 3: /a.js is back, with the same bytes and H2. The browser's HTTP cache still has a fresh /a.js with H1.
//  4. Deploy 4: a new file /c.js with H2; the page loads it before the Service Worker of the deploy installs.
//
// After each installation, every stored entry must carry the headers of its deploy: x-headers of that deploy and no
// x-removed after deploy 1. A 304 merges its headers into the browser's copy and cannot take a header away, so the
// installation must not revalidate (cache: "no-cache") a copy the browser has; it downloads it (cache: "reload").
// The test also prints what each installation downloaded (requests the Service Worker made, their status and size).
//
// SW_JS=<path> runs the same deploys with another sw.js (an earlier one, to compare what it stored and downloaded);
// the checks then report what differs and the test fails.
//
// Usage: node crates/hermet-build/tests/sw_headers_browser.mjs   (Playwright's Chromium; NODE_PATH names where it is)
import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { chromium } from "../../../scripts/playwright.mjs";

const TEMPLATE = fs.readFileSync(process.env.SW_JS || path.join(import.meta.dirname, "../src/service_worker/sw.js"), "utf8");
const REGISTER = fs.readFileSync(path.join(import.meta.dirname, "../src/service_worker/register.js"), "utf8").trim().replace("__HERMET_SW_SCOPE__", '"/"');
const sha256 = (text) => crypto.createHash("sha256").update(text).digest("hex");

const H1 = { "x-headers": "one", "x-removed": "yes", "cross-origin-resource-policy": "same-origin" };
const H2 = { "x-headers": "two" };
const JS = { "/assets/a.0000000000000001.js": "window.a = 1;", "/assets/b.0000000000000002.js": "window.b = 2;", "/assets/c.0000000000000003.js": "window.c = 3;", "/static/font.0000000000000004.js": "window.font = 4;" };
const page = (scripts) => `<!doctype html><html><head><meta charset="utf-8"><title>t</title>${scripts.map((s) => `<script src="${s}"></script>`).join("")}<script>${REGISTER}</script></head><body><p>x</p></body></html>`;

// A deploy: its version, its non-page headers (and their version), the scripts the home page loads, and the headers
// and version of /other/
function deploy(n, headers, scripts, other) {
  const hashed = ["/static/font.0000000000000004.js", ...scripts];
  const pages = { "/": { body: page(hashed), headers: { ...headers, "hermet-sw-version": `home-${n}` } }, "/other/": { body: page([]), headers: { ...other.headers, "hermet-sw-version": other.version } } };
  const files = Object.fromEntries(hashed.map((p) => [p, { body: JS[p], headers }]));
  const sw = TEMPLATE.replace('"__HERMET_SW_VERSION__"', JSON.stringify(`deploy${n}`))
    .replace('"__HERMET_SW_HEADERS_VERSION__"', JSON.stringify(headers === H1 ? "headers-one" : "headers-two"))
    .replace("__HERMET_SW_SCOPE__", '"/"')
    .replace("__HERMET_SW_PAGES__", JSON.stringify(Object.entries(pages).map(([p, v]) => [p, v.headers["hermet-sw-version"]])))
    .replace("__HERMET_SW_HASHED__", JSON.stringify(hashed.map((p) => [p, sha256(JS[p])])))
    .replace("__HERMET_SW_FIXED__", "[]");
  return { n, headers, pages, files, sw };
}
const DEPLOYS = [
  deploy(1, H1, ["/assets/a.0000000000000001.js"], { version: "other-1", headers: H1 }),
  deploy(2, H2, ["/assets/b.0000000000000002.js"], { version: "other-2", headers: H2 }),
  deploy(3, H2, ["/assets/a.0000000000000001.js"], { version: "other-2", headers: H2 }),
  deploy(4, H2, ["/assets/a.0000000000000001.js", "/assets/c.0000000000000003.js"], { version: "other-2", headers: H2 }),
];

let live = DEPLOYS[0];
// What the Service Worker fetched (a fetch() of a worker has Sec-Fetch-Dest: empty), per deploy
let fetched = [];
const server = http.createServer((req, res) => {
  const p = new URL(req.url, "http://x").pathname;
  if (p === "/sw.js") {
    res.writeHead(200, { "content-type": "text/javascript", "cache-control": "no-cache" });
    return res.end(live.sw);
  }
  const item = live.pages[p] || live.files[p];
  if (!item) {
    res.writeHead(404, { "content-type": "text/plain" });
    return res.end("not found");
  }
  const isPage = Boolean(live.pages[p]);
  const etag = `"${sha256(item.body).slice(0, 32)}"`;
  const headers = {
    "content-type": isPage ? "text/html; charset=utf-8" : "text/javascript",
    "cache-control": isPage ? "public, max-age=0, must-revalidate" : "public, max-age=31536000, immutable",
    etag,
    ...item.headers,
  };
  const notModified = req.headers["if-none-match"] === etag;
  if (req.headers["sec-fetch-dest"] === "empty") fetched.push({ path: p, status: notModified ? 304 : 200, bytes: notModified ? 0 : Buffer.byteLength(item.body) });
  res.writeHead(notModified ? 304 : 200, headers);
  res.end(notModified ? undefined : item.body);
});

server.listen(0, "127.0.0.1", async () => {
  const base = `http://127.0.0.1:${server.address().port}`;
  let browser = null;
  let failed = 0;
  const check = (name, ok, detail) => {
    if (!ok) failed++;
    console.log(`${ok ? "OK  " : "NG  "} ${name}${ok ? "" : "  " + JSON.stringify(detail)}`);
  };
  // What the cache of a version holds: each entry's x-headers and x-removed
  const stored = (p, n) =>
    p.evaluate(async (name) => {
      const cache = await caches.open(name);
      const out = {};
      for (const request of await cache.keys()) {
        const path = new URL(request.url).pathname;
        if (path === "/sw.js") continue;
        const response = await cache.match(request);
        out[path] = { headers: response.headers.get("x-headers"), removed: response.headers.get("x-removed") };
      }
      return out;
    }, `hermet-sw / deploy${n}`);
  const waitFor = async (p, fn, arg, what) => {
    for (let i = 0; i < 100; i++) {
      if (await p.evaluate(fn, arg)) return;
      await new Promise((r) => setTimeout(r, 100));
    }
    throw new Error(`timed out waiting for ${what}`);
  };
  const report = (d) => {
    const total = fetched.reduce((s, f) => s + f.bytes, 0);
    console.log(`     deploy ${d.n}: the installation made ${fetched.length} requests: ${fetched.map((f) => `${f.path} ${f.status}`).join(", ")} (${total} bytes of contents)`);
  };
  const expectStored = async (p, d) => {
    const got = await stored(p, d.n);
    const want = Object.fromEntries([...Object.keys(d.pages), ...Object.keys(d.files)].map((path) => [path, { headers: d.headers["x-headers"], removed: d.headers["x-removed"] || null }]));
    check(`deploy ${d.n}: every stored entry carries the headers of deploy ${d.n}`, JSON.stringify(Object.entries(got).sort()) === JSON.stringify(Object.entries(want).sort()), { got, want });
  };
  try {
    browser = await chromium.launch();
    const context = await browser.newContext();
    // Deploy 1: the first installation
    let p = await context.newPage();
    await p.goto(base + "/", { waitUntil: "load" });
    await waitFor(p, () => navigator.serviceWorker.getRegistration().then((r) => r?.active?.state === "activated"), null, "the first version to be active");
    report(DEPLOYS[0]);
    await expectStored(p, DEPLOYS[0]);

    for (const d of DEPLOYS.slice(1)) {
      live = d;
      // The page of the new deploy is opened while the version before is active: it loads its files (the new ones from
      // the network, through the version before), then the browser finds the new /sw.js and installs it
      await p.goto(base + "/", { waitUntil: "load" });
      fetched = [];
      await p.evaluate(() => navigator.serviceWorker.getRegistration().then((r) => r.update()));
      await waitFor(p, (name) => caches.has(name).then((has) => has && caches.open(name)).then((c) => c && c.match("/sw.js?complete")).then(Boolean), `hermet-sw / deploy${d.n}`, `deploy ${d.n} to be installed`);
      report(d);
      // The new version takes over once the pages of the version before are closed, and deletes the earlier caches
      await p.close();
      p = await context.newPage();
      await p.goto(base + "/other/", { waitUntil: "load" });
      await waitFor(p, (n) => caches.keys().then((k) => k.length === 1 && k[0] === `hermet-sw / deploy${n}`), d.n, `deploy ${d.n} to be the only cache`);
      await expectStored(p, d);
    }
  } catch (error) {
    failed++;
    console.log("NG   " + error.message);
  } finally {
    if (browser) await browser.close();
    server.close();
  }
  if (failed) {
    console.log(`\n${failed} check(s) failed`);
    process.exit(1);
  }
  console.log("\nAll Service Worker header checks passed");
});
