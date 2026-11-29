// Service Worker (/sw.js). Guide sample (lw-search-sw-decide in plan 6.1). The page renderer (render/src/main.rs)
// fills in the VERSION and PAGES markers below and places the result at /sw.js in Static Assets (Cache-Control: no-cache).
//
// - The version (VERSION) is derived from the generated pages and this file. When a page changes, /sw.js changes too, so the browser fetches the update
// - install: fetch every generated page into this version's cache. If any page fails, delete the partly built cache;
//   this version is not installed (the current version keeps serving its stored pages). Activate right away
// - activate: delete only this guide's old version caches (hermet-guide-...) and the caches of the current site being migrated from
//   (pages-v1, static-v1). Cache Storage is shared by the whole origin, so other caches are left alone. Take control of open pages
// - navigation: handle only the generated pages (PAGES). Serve from this version's cache when present (pages change only on
//   deploy, and every deploy changes the version). Otherwise fetch from the network and store it if storable. Offline with no cache
//   entry, return a browser error. URLs not in PAGES (search results etc.) bypass the Service Worker and are not stored
//
// Only same-origin, non-redirected 200 HTML responses are stored (production sits behind Cloudflare Access; this keeps the
// login screen shown after a session expires from being stored as a page. Same condition as the current site's sw.js).

const VERSION = "__HERMET_GUIDE_SW_VERSION__";
const PAGES = __HERMET_GUIDE_SW_PAGES__;
const PREFIX = "hermet-guide-";
const CACHE = `${PREFIX}${VERSION}`;
// Caches of the site being migrated from (the current learn-workers-rs sw.js)
const LEGACY = ["pages-v1", "static-v1"];

self.addEventListener("install", (event) => {
  event.waitUntil(
    (async () => {
      const cache = await caches.open(CACHE);
      try {
        for (const url of PAGES) {
          const res = await fetch(url, { cache: "no-cache" });
          if (!isStorable(res)) throw new Error(`cannot store ${url} (${res.status})`);
          await cache.put(url, res);
        }
      } catch (e) {
        await caches.delete(CACHE);
        throw e;
      }
      await self.skipWaiting();
    })(),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      for (const name of await caches.keys()) {
        if (name !== CACHE && (name.startsWith(PREFIX) || LEGACY.includes(name))) await caches.delete(name);
      }
      await self.clients.claim();
    })(),
  );
});

self.addEventListener("fetch", (event) => {
  const req = event.request;
  if (req.method !== "GET" || req.mode !== "navigate") return;
  const url = new URL(req.url);
  if (url.origin !== self.location.origin || !PAGES.includes(url.pathname)) return;
  event.respondWith(navigate(req, url));
});

async function navigate(req, url) {
  const cache = await caches.open(CACHE);
  const key = new URL(url.pathname, url.origin).href;
  const hit = await cache.match(key);
  if (hit) return hit;
  try {
    const res = await fetch(req);
    if (isStorable(res)) await cache.put(key, res.clone());
    return res;
  } catch {
    return Response.error();
  }
}

function isStorable(res) {
  return res && res.status === 200 && !res.redirected && res.type === "basic" && (res.headers.get("Content-Type") || "").startsWith("text/html");
}
