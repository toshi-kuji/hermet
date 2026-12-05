// A probe without Hermet: a Service Worker that stores files into a cache named by its version, as Hermet's does, and
// a second version whose installation fails half way. Does the cache of the version in use keep its entries?
// Four ways of failing, each on a port (an origin) of its own:
//   as-is    the cache of the failed version is deleted as soon as one file fails (others are still being stored)
//   settled  it is deleted after every file under way has ended
//   kept     it is not deleted
//   plain    as-is, with cache names without a space or a slash
// Usage: BROWSER=webkit node tests/cache-probe.cjs
const http = require("http");
const playwright = require("playwright");
const engine = process.env.BROWSER || "chromium";
const files = ["/f1", "/f2", "/f3", "/f4", "/f5", "/f6", "/f7", "/f8"];
const worker = (version, way) => `
const VERSION = ${version};
const WAY = "${way}";
const CACHE = WAY === "plain" ? "probe-v" + VERSION : "probe / " + VERSION;
const FILES = ${JSON.stringify(files)};
self.addEventListener("install", (event) => event.waitUntil(store()));
async function store() {
  const cache = await caches.open(CACHE);
  let next = 0;
  const one = async () => { while (next < FILES.length) await keep(cache, FILES[next++]); };
  const all = Array.from({ length: 6 }, one);
  try {
    await Promise.all(all);
    await cache.put("/done", new Response("done"));
  } catch (error) {
    if (WAY === "settled") await Promise.allSettled(all);
    if (WAY !== "kept") await caches.delete(CACHE);
    throw error;
  }
}
async function keep(cache, path) {
  const response = await fetch(path, { cache: "no-cache" });
  if (response.status !== 200) throw new Error(path + " not stored");
  await cache.put(path, response);
}
self.addEventListener("fetch", () => {});
`;
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
(async () => {
  const browser = await playwright[engine].launch();
  console.log(`${engine} ${browser.version()}`);
  let port = 8800;
  for (const way of ["as-is", "settled", "kept", "plain"]) {
    const state = { version: 1, bad: "" };
    const server = http.createServer((req, res) => {
      const p = new URL(req.url, "http://x").pathname;
      if (p === "/") { res.writeHead(200, { "content-type": "text/html" }); return res.end("<!doctype html><title>probe</title>"); }
      if (p === "/sw.js") { res.writeHead(200, { "content-type": "text/javascript", "cache-control": "no-cache" }); return res.end(worker(state.version, way)); }
      if (p === state.bad) { res.writeHead(500); return res.end("no"); }
      // Slow enough that files are under way when one fails
      setTimeout(() => { res.writeHead(200, { "content-type": "text/plain" }); res.end(`body of ${p} `.repeat(200)); }, p === "/f1" ? 0 : 150);
    });
    port++;
    await new Promise((r) => server.listen(port, "127.0.0.1", r));
    const page = await (await browser.newContext()).newPage();
    await page.goto(`http://127.0.0.1:${port}/`);
    const name = way === "plain" ? "probe-v1" : "probe / 1";
    const look = () => page.evaluate(async (name) => {
      const r = await navigator.serviceWorker.getRegistration("/");
      return { active: !!r?.active, waiting: !!r?.waiting, installing: !!r?.installing, caches: (await caches.keys()).sort(), inUse: (await caches.has(name)) ? (await (await caches.open(name)).keys()).length : "no cache" };
    }, name);
    await page.evaluate(() => navigator.serviceWorker.register("/sw.js", { scope: "/" }));
    for (let i = 0; i < 80; i++) { const s = await look(); if (s.active && !s.installing) break; await wait(250); }
    const out = { way, first: await look() };
    for (const [step, bad] of [["failed1", "/f1"], ["failed2", "/f7"]]) {
      state.version++;
      state.bad = bad;
      await page.evaluate(async () => { const r = await navigator.serviceWorker.getRegistration("/"); await r.update().catch(() => {}); });
      for (let i = 0; i < 80; i++) { if (!(await look()).installing) break; await wait(250); }
      await wait(1500);
      out[step] = await look();
    }
    console.log(JSON.stringify(out));
    await page.close();
    server.close();
    server.closeAllConnections?.();
  }
  await browser.close();
})();
