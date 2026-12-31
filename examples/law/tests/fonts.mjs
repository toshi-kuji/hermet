// Opens the public files (the serif font and images) without the browser cache and measures them (plan 11.2).
//  - Number of font files fetched, and bytes transferred (content-length; the compressed size if compressed)
//  - HTML size (the @font-face rules are in an inline <style>, so they ride on every HTML response)
//  - Whether the font was actually applied, and whether there are CSP violations
// It also opens a second page in the same context and checks that the font comes from the browser cache (not fetched again).
//
// Usage: node tests/fonts.mjs [http://127.0.0.1:8789] [path ...]
import * as playwright from "../../../scripts/playwright.mjs";
const browserName = process.env.HERMET_BROWSER || "chromium";
const browserType = playwright[browserName];
const base = (process.argv[2] || "http://127.0.0.1:8789").replace(/\/$/, "");
const paths = process.argv.slice(3).length ? process.argv.slice(3) : ["/law/kenpo/7", "/law/kenpo"];

(async () => {
  const local = base.startsWith("http://127.0.0.1");
  const proxy = !local && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY } : undefined;
  const browser = await browserType.launch(proxy ? { proxy } : {});
  const context = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
  const page = await context.newPage();
  await page.addInitScript(() => {
    window.__violations = [];
    document.addEventListener("securitypolicyviolation", (e) => window.__violations.push(`${e.effectiveDirective} ${e.blockedURI}`));
  });
  // Bytes transferred are counted from Chromium's DevTools records (Network): the bytes actually received from the network (after compression).
  // Files used from the browser cache are separated by fromDiskCache / fromMemoryCache
  const cdp = await context.newCDPSession(page);
  await cdp.send("Network.enable");
  const reqs = new Map();
  cdp.on("Network.requestWillBeSent", (e) => reqs.set(e.requestId, { ...(reqs.get(e.requestId) || {}), url: e.request.url }));
  cdp.on("Network.responseReceived", (e) => {
    const r = reqs.get(e.requestId) || {};
    reqs.set(e.requestId, { ...r, url: e.response.url, status: e.response.status, cached: e.response.fromDiskCache || e.response.fromServiceWorker });
  });
  cdp.on("Network.requestServedFromCache", (e) => reqs.set(e.requestId, { ...(reqs.get(e.requestId) || {}), cached: true }));
  cdp.on("Network.loadingFinished", (e) => reqs.set(e.requestId, { ...(reqs.get(e.requestId) || {}), bytes: e.encodedDataLength }));
  const results = [];
  for (const p of paths) {
    reqs.clear();
    await page.goto(base + p, { waitUntil: "load" });
    await page.evaluate(() => document.fonts.ready);
    await page.waitForTimeout(800);
    const seen = [...reqs.values()].filter((r) => r.url && new URL(r.url).origin === new URL(base).origin).map((r) => ({ path: new URL(r.url).pathname, cached: !!r.cached || !r.bytes, encoded: r.bytes || 0 }));
    const fontApplied = await page.evaluate(() => document.fonts.check('17px "Noto Serif JP"', "天皇は、日本国の象徴"));
    const loadedFaces = await page.evaluate(() => [...document.fonts].filter((f) => f.status === "loaded").length);
    const fonts = seen.filter((s) => s.path.startsWith("/static/fonts/"));
    const fetched = fonts.filter((s) => !s.cached);
    const html = seen.find((s) => s.path === p);
    const htmlDecoded = await page.evaluate(() => document.documentElement.outerHTML.length);
    const sum = (list) => list.reduce((a, s) => a + s.encoded, 0);
    results.push({
      path: p,
      htmlTransferBytes: html?.encoded ?? null,
      htmlChars: htmlDecoded,
      fontsUsed: fonts.length,
      fontsFetched: fetched.length,
      fontsFromCache: fonts.length - fetched.length,
      fontTransferBytes: sum(fetched),
      images: seen.filter((s) => s.path.startsWith("/static/img/")).map((s) => (s.cached ? "cache" : "fetched")).join(","),
      loadedFaces,
      fontApplied,
    });
  }
  const violations = await page.evaluate(() => window.__violations);
  await browser.close();
  for (const r of results) console.log(JSON.stringify(r));
  console.log(`CSP violations: ${JSON.stringify(violations)}  url: ${base}  browser: ${browserName}`);
})().catch((e) => { console.error(e); process.exit(2); });
