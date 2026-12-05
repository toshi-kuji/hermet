// A probe of Cache Storage alone (no Service Worker, no Hermet): does deleting one cache leave another cache of the
// same origin as it was? Usage: BROWSER=webkit node tests/cache-probe.cjs
const http = require("http");
const playwright = require("playwright");
const engine = process.env.BROWSER || "chromium";
const server = http.createServer((req, res) => {
  res.writeHead(200, { "content-type": req.url === "/" ? "text/html" : "text/plain" });
  res.end(req.url === "/" ? "<!doctype html><title>probe</title>" : `body of ${req.url}`);
});
(async () => {
  await new Promise((r) => server.listen(8798, "127.0.0.1", r));
  const browser = await playwright[engine].launch();
  console.log(`${engine} ${browser.version()}`);
  const page = await (await browser.newContext()).newPage();
  await page.goto("http://127.0.0.1:8798/");
  const result = await page.evaluate(async () => {
    const urls = ["/a", "/b", "/c", "/d", "/e", "/f"];
    const names = async (name) => (await (await caches.open(name)).keys()).map((r) => new URL(r.url).pathname).sort().join(" ");
    const out = {};
    // 1. Responses made in the page; the second cache is deleted after its puts are done
    let one = await caches.open("probe one 1");
    for (const u of urls) await one.put(u, new Response(u));
    let two = await caches.open("probe one 2");
    for (const u of urls.slice(0, 3)) await two.put(u, new Response(u));
    await caches.delete("probe one 2");
    out.made = await names("probe one 1");
    // 2. Fetched responses, as an installation stores them
    one = await caches.open("probe two 1");
    for (const u of urls) await one.put(u, await fetch(u, { cache: "no-cache" }));
    two = await caches.open("probe two 2");
    for (const u of urls.slice(0, 3)) await two.put(u, await fetch(u, { cache: "no-cache" }));
    await caches.delete("probe two 2");
    out.fetched = await names("probe two 1");
    // 3. The second cache is deleted while puts into it are under way
    one = await caches.open("probe three 1");
    for (const u of urls) await one.put(u, await fetch(u, { cache: "no-cache" }));
    two = await caches.open("probe three 2");
    const under = urls.map(async (u) => two.put(u, await fetch(u, { cache: "no-cache" })).catch((e) => String(e)));
    await two.put("/a", await fetch("/a"));
    await caches.delete("probe three 2");
    await Promise.all(under);
    out.underWay = await names("probe three 1");
    out.caches = (await caches.keys()).sort();
    return out;
  });
  console.log(JSON.stringify(result, null, 1));
  await browser.close();
  server.close();
})();
