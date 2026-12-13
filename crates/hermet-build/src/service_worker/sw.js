// Hermet's Service Worker (/sw.js). Static generation writes this file from the finished pages; a site does not write
// or change it. It stores the generated pages under its scope and the files of the site they need, and answers with
// them when the network cannot be reached.
//
// - VERSION: made from the scope, this file, every stored file's contents and the headers the pages are served with.
// - HEADERS_VERSION: made from the non-page rules of _headers (the headers static and asset files are served with).
// - SCOPE: the scope the site declares, or null when the site removes its Service Worker.
// - PAGES: the generated pages under the scope, with each page's version. HASHED: files whose URL carries a hash of
//   their contents, with the SHA-256 of each. FIXED: the other files (a fixed URL), with the SHA-256 of each.
//
// A registration whose scope is not SCOPE (the site changed its scope, or removes its Service Worker) stores nothing,
// answers nothing, and when it becomes active deletes its own caches and unregisters itself.
const VERSION = "__HERMET_SW_VERSION__";
const HEADERS_VERSION = "__HERMET_SW_HEADERS_VERSION__";
const SCOPE = __HERMET_SW_SCOPE__;
const PAGES = new Map(__HERMET_SW_PAGES__);
const HASHED = new Map(__HERMET_SW_HASHED__);
const FIXED = new Map(__HERMET_SW_FIXED__);
// The response header a generated page carries its version in (written by static generation into _headers)
const HEADER = "hermet-sw-version";
// The response header on the COMPLETE marker carrying HEADERS_VERSION
const HEADERS_HEADER = "hermet-sw-headers";
// The response header on the COMPLETE marker carrying the format of the cache. Nothing is reused from a cache of
// another format: a cache an earlier sw.js wrote can hold entries with the headers of an earlier deploy (it took files
// from the browser's HTTP cache and revalidated others; Issue #292), so the first installation after it downloads
// every page and file once. Raise FORMAT when what a cache holds can no longer be trusted as it is
const FORMAT_HEADER = "hermet-sw-format";
const FORMAT = "2";
// Cache names: "hermet-sw <scope> <version>". Cache Storage is shared by the whole origin: only these are touched
const PREFIX = "hermet-sw ";
const HERE = new URL(self.registration.scope).pathname;
const MINE = HERE === SCOPE;
const CACHE = `${PREFIX}${SCOPE} ${VERSION}`;
// How many files are fetched at a time while a version is installed
const AT_A_TIME = 6;
// The entry written last into a version's cache (no page or file is at this URL): a cache that has it is complete
const COMPLETE = new URL("/sw.js?complete", self.location.origin).href;

// The URL a stored path is fetched and kept under (paths are kept decoded; each segment is encoded here)
const href = (path) => new URL(path.split("/").map(encodeURIComponent).join("/"), self.location.origin).href;
const decoded = (pathname) => {
  try {
    return decodeURIComponent(pathname);
  } catch {
    return null;
  }
};
const hex = (buffer) => Array.from(new Uint8Array(buffer), (b) => b.toString(16).padStart(2, "0")).join("");

// install: store every page and file of this version, reusing unchanged entries from prior complete caches of the same
// scope and format. A page must carry its per-page version in its header (its contents are not compared: Cloudflare can change
// HTML on its way out); every other file must have the contents the build recorded.
// If one cannot be stored, the others stop, the partly built cache is deleted and this version is not installed: the
// current one keeps answering. A complete cache of this version that is already there (a deploy went back to a version that is still
// active, or still waiting) is left as it is: it is not written to, and not deleted when this installation fails.
// No skipWaiting(): a new version takes over after the pages opened under the current one are closed.
self.addEventListener("install", (event) => {
  if (MINE) event.waitUntil(store());
});

async function store() {
  if ((await caches.has(CACHE)) && (await (await caches.open(CACHE)).match(COMPLETE))) return;
  const mine = `${PREFIX}${SCOPE} `;
  const prior = [];
  for (const name of await caches.keys()) {
    if (!name.startsWith(mine) || name === CACHE) continue;
    const old = await caches.open(name);
    const mark = await old.match(COMPLETE);
    if (!mark || mark.headers.get(FORMAT_HEADER) !== FORMAT) continue;
    prior.push({ cache: old, headersMatch: mark.headers.get(HEADERS_HEADER) === HEADERS_VERSION });
  }
  const cache = await caches.open(CACHE);
  const wanted = [
    ...[...PAGES].map(([path, version]) => ["page", path, version]),
    ...[...HASHED].map(([path, hash]) => ["hashed", path, hash]),
    ...[...FIXED].map(([path, hash]) => ["fixed", path, hash]),
  ];
  // When one file cannot be stored, the others stop: no new file is fetched, and the ones under way are given up.
  // The cache is deleted only after all of them have ended, so nothing is written to it after it is deleted
  const stop = new AbortController();
  let next = 0;
  let failure = null;
  const worker = async () => {
    try {
      while (next < wanted.length && !stop.signal.aborted) {
        const [kind, path, expected] = wanted[next++];
        await keep(cache, prior, kind, path, expected, stop.signal);
      }
    } catch (error) {
      if (failure === null) failure = error;
      stop.abort();
    }
  };
  await Promise.all(Array.from({ length: AT_A_TIME }, worker));
  // The mark is written last, and a mark that cannot be written (no room left, say) is a failure like a file's
  if (failure === null) {
    try {
      await cache.put(COMPLETE, new Response(VERSION, { headers: { [HEADERS_HEADER]: HEADERS_VERSION, [FORMAT_HEADER]: FORMAT } }));
    } catch (error) {
      failure = error;
    }
  }
  if (failure !== null) {
    await caches.delete(CACHE);
    throw failure;
  }
}

function checkResponse(response, path) {
  if (response.status !== 200 || response.redirected || response.type !== "basic") throw new Error(`${path}: not stored (status ${response.status})`);
  if (/(^|[\s,])(private|no-store)($|[\s,=])/i.test(response.headers.get("cache-control") || "")) throw new Error(`${path}: not stored (private or no-store)`);
}

async function keep(cache, prior, kind, path, expected, signal) {
  const url = href(path);
  for (const { cache: old, headersMatch } of prior) {
    if (signal.aborted) throw new Error(`${path}: not stored (another file failed)`);
    if (kind === "page") {
      const cached = await old.match(url);
      if (cached && cached.headers.get(HEADER) === expected) {
        if (signal.aborted) throw new Error(`${path}: not stored (another file failed)`);
        await cache.put(url, cached);
        return;
      }
    } else if (headersMatch) {
      const cached = await old.match(url);
      if (!cached) continue;
      if (hex(await crypto.subtle.digest("SHA-256", await cached.clone().arrayBuffer())) === expected) {
        if (signal.aborted) throw new Error(`${path}: not stored (another file failed)`);
        await cache.put(url, cached);
        return;
      }
    }
  }
  // Downloaded in full, not taken from the browser's HTTP cache or revalidated there: a copy the browser kept can be of
  // an earlier deploy with the same bytes and other headers (a hashed file removed and later restored), and a 304 only
  // adds its headers to that copy (a header the server no longer sends stays, and a browser may keep some as they were)
  const response = await fetch(url, { cache: "reload", signal });
  checkResponse(response, path);
  if (kind === "page") {
    if (response.headers.get(HEADER) !== expected) throw new Error(`${path}: not of version ${expected}`);
  } else if (hex(await crypto.subtle.digest("SHA-256", await response.clone().arrayBuffer())) !== expected) {
    throw new Error(`${path}: not of version ${VERSION} (other contents)`);
  }
  if (signal.aborted) throw new Error(`${path}: not stored (another file failed)`);
  await cache.put(url, response);
}

// activate: delete the caches of this registration's scope that are not this version's. A registration of another
// scope deletes all of its caches and unregisters itself. Caches of other scopes and of other programs are left alone.
self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      const mine = `${PREFIX}${HERE} `;
      for (const name of await caches.keys()) {
        if (name.startsWith(mine) && !(MINE && name === CACHE)) await caches.delete(name);
      }
      if (!MINE) await self.registration.unregister();
    })(),
  );
});

// fetch: a file with a hash in its URL comes from the cache, and from the network when it is not there (a new page
// names files this version does not have). A page or a file at a fixed URL comes from the network, and from the cache
// only when the network cannot be reached. Everything else is not answered here: it goes to the network untouched.
// Nothing is stored here.
self.addEventListener("fetch", (event) => {
  if (!MINE) return;
  const request = event.request;
  if (request.method !== "GET" || request.headers.has("range")) return;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin) return;
  const path = decoded(url.pathname);
  if (path === null) return;
  if (HASHED.has(path)) event.respondWith(fromCache(request, path));
  else if (PAGES.has(path) || FIXED.has(path)) event.respondWith(fromNetwork(request, path));
});

async function stored(path) {
  return (await caches.open(CACHE)).match(href(path));
}

async function fromCache(request, path) {
  return (await stored(path)) || fetch(request);
}

// The request goes to the network with its own URL; the query string is left out only in the lookup of the stored copy
async function fromNetwork(request, path) {
  try {
    return await fetch(request);
  } catch {
    return (await stored(path)) || Response.error();
  }
}
