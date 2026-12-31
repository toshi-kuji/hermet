// Service Worker (/sw.js). Guide sample (lw-search-sw-decide in plan 6.1). The page renderer (render/src/main.rs)
// fills in the VERSION and PAGES markers below and places the result at /sw.js in Static Assets (Cache-Control: no-cache).
//
// - The version (VERSION) is derived from the generated pages and this file. When a page changes, /sw.js changes too, so the browser fetches the update
// - install: fetch every generated page into this version's cache. If any page fails, delete the partly built cache;
//   this version is not installed (the current version keeps serving its stored pages). Activate right away
// - activate: delete the caches of this scope that are not this version's. Cache Storage is shared by the whole origin,
//   so the caches of another scope, such as another copy of this guide under a path of the host, are left alone. A guide
//   at the root also deletes what was at the root before: its own caches from when they had no scope in their name, and
//   those of the site being migrated from (pages-v1, static-v1). Take control of open pages
// - navigation: ask the network for each generated page, including when a copy is stored. Honor redirects and HTTP errors.
//   Only if fetch fails, use the copy saved at install time. Other URLs (search results etc.) bypass the Service Worker.
//
// Only same-origin, non-redirected 200 HTML responses are stored. An offline copy can still be read after the
// visitor's Cloudflare Access session expires. Use this only for pages that may remain available offline.

const VERSION = "__HERMET_GUIDE_SW_VERSION__";
const PAGES = __HERMET_GUIDE_SW_PAGES__;
// Cache names: "hermet-guide <scope> <version>". A path has no space, so no scope is the start of another's name
const SCOPE = new URL(self.registration.scope).pathname;
const PREFIX = `hermet-guide ${SCOPE} `;
const CACHE = `${PREFIX}${VERSION}`;
// The caches a guide at the root takes over: the current learn-workers-rs sw.js, and this file before the scope was in the names
const LEGACY = (name) => SCOPE === "/" && (name === "pages-v1" || name === "static-v1" || name.startsWith("hermet-guide-"));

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
        if (name !== CACHE && (name.startsWith(PREFIX) || LEGACY(name))) await caches.delete(name);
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
  try {
    return await fetch(req);
  } catch {
    const key = new URL(url.pathname, url.origin).href;
    const hit = await (await caches.open(CACHE)).match(key);
    return hit || Response.error();
  }
}

function isStorable(res) {
  return res && res.status === 200 && !res.redirected && res.type === "basic" && (res.headers.get("Content-Type") || "").startsWith("text/html");
}
