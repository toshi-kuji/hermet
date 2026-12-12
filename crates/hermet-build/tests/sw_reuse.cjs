// Unit tests for Service Worker cache reuse (src/service_worker/sw.js) in Node.js.
// Usage: node crates/hermet-build/tests/sw_reuse.cjs
//
// Executes the real sw.js template inside a vm context with mocked Cache Storage, fetch, and crypto.subtle.digest
// to verify:
//  1. First deploy fetches all entries (with cache: "no-cache") and writes COMPLETE with hermet-sw-headers.
//  2. Second deploy with 1 changed page, 1 changed HASHED asset, and 1 changed FIXED asset performs O(changed)
//     fetches, hashes reused HASHED and FIXED assets locally to verify SHA-256, and omits cache: "no-cache" on
//     new HASHED assets when all prior complete caches share HEADERS_VERSION.
//  3. Corrupt HASHED entry in a prior complete cache fails SHA-256 and is re-fetched from the network.
//  4. Missing HASHED asset (with all prior complete caches matching HEADERS_VERSION) fetches without cache: "no-cache",
//     and retries once with cache: "no-cache" on SHA-256 mismatch.
//  5. Upgrade from an older Hermet cache (no hermet-sw-headers on COMPLETE, global VERSION on pages) safely re-fetches
//     with cache: "no-cache".
//  6. Incomplete prior caches (no COMPLETE marker) are ignored during reuse.
//  7. Changing HEADERS_VERSION triggers full re-fetch of HASHED and FIXED assets with cache: "no-cache" while still
//     reusing unchanged pages.
//  8. Multi-generation oscillation (prior cache A with headers X without target HASHED file, prior cache B with
//     headers Y containing target HASHED file, Deploy C with headers X) revalidates with cache: "no-cache" and
//     stores headers X rather than stale headers Y.
//  9. Fetch failure during install aborts remaining workers, deletes only the new partial cache, and keeps prior caches.
// 10. The fetch handler works with PAGES as a Map (PAGES.has(path)).
// 11. One version for all stored pages (what the build writes when the pages' _headers rules have to be folded,
//     Issue #280): going from a version each to one version fetches every page and reuses the other files; with one
//     version, a deploy that changes no page reuses every page, and a deploy that changes one page fetches all of
//     them; going back to a version each fetches every page. A page answered with another version than the one
//     expected is not stored.
const assert = require("assert");
const crypto = require("crypto");
const fs = require("fs");
const path = require("path");
const vm = require("vm");

const TEMPLATE = fs.readFileSync(path.join(__dirname, "../src/service_worker/sw.js"), "utf8");
const ORIGIN = "https://example.test";

function sha256Hex(text) {
  return crypto.createHash("sha256").update(Buffer.from(text)).digest("hex");
}

function makeResponse(body, { status = 200, redirected = false, type = "basic", headers = {} } = {}) {
  const bytes = Buffer.isBuffer(body) ? body : Buffer.from(String(body));
  const hdrs = new Headers(headers);
  return {
    status,
    redirected,
    type,
    headers: hdrs,
    clone() {
      return makeResponse(Buffer.from(bytes), { status, redirected, type, headers: Object.fromEntries(hdrs.entries()) });
    },
    async arrayBuffer() {
      return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
    },
    async text() {
      return bytes.toString("utf8");
    },
  };
}

class MockCache {
  constructor() {
    this.entries = new Map();
  }
  async match(req) {
    const key = typeof req === "string" ? req : req.url;
    const hit = this.entries.get(key);
    return hit ? hit.clone() : undefined;
  }
  async put(req, res) {
    const key = typeof req === "string" ? req : req.url;
    this.entries.set(key, res.clone());
  }
  async keys() {
    return [...this.entries.keys()].map((url) => ({ url }));
  }
}

class MockCaches {
  constructor() {
    this.stores = new Map();
  }
  async has(name) {
    return this.stores.has(name);
  }
  async open(name) {
    if (!this.stores.has(name)) this.stores.set(name, new MockCache());
    return this.stores.get(name);
  }
  async delete(name) {
    return this.stores.delete(name);
  }
  async keys() {
    return [...this.stores.keys()];
  }
}

function renderSw({ version, headersVersion, scope = "/", pages = [], hashed = [], fixed = [] }) {
  return TEMPLATE
    .replace('"__HERMET_SW_VERSION__"', JSON.stringify(version))
    .replace('"__HERMET_SW_HEADERS_VERSION__"', JSON.stringify(headersVersion))
    .replace("__HERMET_SW_SCOPE__", JSON.stringify(scope))
    .replace("__HERMET_SW_PAGES__", JSON.stringify(pages))
    .replace("__HERMET_SW_HASHED__", JSON.stringify(hashed))
    .replace("__HERMET_SW_FIXED__", JSON.stringify(fixed));
}

function loadSw(config, { caches, fetchImpl, scope = "/" }) {
  const listeners = new Map();
  const digestCalls = [];
  const fetchCalls = [];
  const self = {
    location: new URL(`${ORIGIN}/sw.js`),
    registration: { scope: new URL(scope, ORIGIN).href, unregister: async () => true },
    addEventListener(type, fn) {
      listeners.set(type, fn);
    },
  };
  const context = vm.createContext({
    self,
    caches,
    URL,
    Headers,
    AbortController,
    Response: class MockResponse {
      constructor(body, init = {}) {
        return makeResponse(body, init);
      }
      static error() {
        return makeResponse("", { status: 0, type: "error" });
      }
    },
    crypto: {
      subtle: {
        async digest(algo, buf) {
          const raw = Buffer.from(buf);
          digestCalls.push({ algo, text: raw.toString("utf8") });
          const hash = crypto.createHash("sha256").update(raw).digest();
          return hash.buffer.slice(hash.byteOffset, hash.byteOffset + hash.byteLength);
        },
      },
    },
    fetch: async (input, init = {}) => {
      const url = typeof input === "string" ? input : input.url;
      fetchCalls.push({ pathname: new URL(url).pathname, cache: init.cache, aborted: Boolean(init.signal?.aborted) });
      return fetchImpl(url, init);
    },
  });
  vm.runInContext(renderSw(config), context);
  async function runEvent(type, extra = {}) {
    const fn = listeners.get(type);
    let promise;
    fn({
      ...extra,
      waitUntil(p) {
        promise = p;
      },
      respondWith(p) {
        promise = p;
      },
    });
    return promise;
  }
  return { runEvent, digestCalls, fetchCalls };
}

(async () => {
  // --- Scenario 1 & 2: Two consecutive deploys with O(changed) fetches and zero hashes on reused HASHED ---
  {
    const caches = new MockCaches();
    const assetsV1 = {
      "/": { body: "<h1>home v1</h1>", headers: { "hermet-sw-version": "page-home-v1" } },
      "/about/": { body: "<h1>about v1</h1>", headers: { "hermet-sw-version": "page-about-v1" } },
      "/assets/app.0123456789abcdef.js": { body: "console.log('app1');" },
      "/static/font.abcdef0123456789.woff2": { body: "font-bytes-v1" },
      "/logo.svg": { body: "<svg>v1</svg>" },
      "/favicon.ico": { body: "ico-v1" },
    };
    const fetchFrom = (map) => async (url) => {
      const p = new URL(url).pathname;
      const item = map[p];
      if (!item) return makeResponse("not found", { status: 404 });
      return makeResponse(item.body, { headers: item.headers || {} });
    };

    const sw1 = loadSw(
      {
        version: "deploy0000000001",
        headersVersion: "headers000000001",
        pages: [
          ["/", "page-home-v1"],
          ["/about/", "page-about-v1"],
        ],
        hashed: [
          ["/assets/app.0123456789abcdef.js", sha256Hex(assetsV1["/assets/app.0123456789abcdef.js"].body)],
          ["/static/font.abcdef0123456789.woff2", sha256Hex(assetsV1["/static/font.abcdef0123456789.woff2"].body)],
        ],
        fixed: [
          ["/logo.svg", sha256Hex(assetsV1["/logo.svg"].body)],
          ["/favicon.ico", sha256Hex(assetsV1["/favicon.ico"].body)],
        ],
      },
      { caches, fetchImpl: fetchFrom(assetsV1) },
    );
    await sw1.runEvent("install");

    // First deploy fetches all 6 entries
    assert.strictEqual(sw1.fetchCalls.length, 6, `expected 6 fetches on v1, got ${JSON.stringify(sw1.fetchCalls)}`);
    // First deploy has no prior complete cache with matching HEADERS_VERSION, so every fetch revalidates
    const hashedFetchesV1 = sw1.fetchCalls.filter((c) => c.pathname.startsWith("/assets/") || c.pathname.startsWith("/static/"));
    assert.strictEqual(hashedFetchesV1.length, 2);
    for (const c of hashedFetchesV1) {
      assert.strictEqual(c.cache, "no-cache", `first-deploy HASHED fetch must revalidate with cache: "no-cache", got ${JSON.stringify(c)}`);
    }
    // COMPLETE marker stores hermet-sw-headers
    const cache1 = await caches.open("hermet-sw / deploy0000000001");
    const mark1 = await cache1.match(`${ORIGIN}/sw.js?complete`);
    assert.strictEqual(mark1.headers.get("hermet-sw-headers"), "headers000000001");

    // Deploy 2: "/" changed, new hashed asset "/assets/app.1111111111111111.js", "/logo.svg" changed.
    // Unchanged: "/about/", "/static/font.abcdef0123456789.woff2", "/favicon.ico".
    const assetsV2 = {
      ...assetsV1,
      "/": { body: "<h1>home v2</h1>", headers: { "hermet-sw-version": "page-home-v2" } },
      "/assets/app.1111111111111111.js": { body: "console.log('app2');" },
      "/logo.svg": { body: "<svg>v2</svg>" },
    };
    const sw2 = loadSw(
      {
        version: "deploy0000000002",
        headersVersion: "headers000000001",
        pages: [
          ["/", "page-home-v2"],
          ["/about/", "page-about-v1"],
        ],
        hashed: [
          ["/assets/app.1111111111111111.js", sha256Hex(assetsV2["/assets/app.1111111111111111.js"].body)],
          ["/static/font.abcdef0123456789.woff2", sha256Hex(assetsV2["/static/font.abcdef0123456789.woff2"].body)],
        ],
        fixed: [
          ["/logo.svg", sha256Hex(assetsV2["/logo.svg"].body)],
          ["/favicon.ico", sha256Hex(assetsV2["/favicon.ico"].body)],
        ],
      },
      { caches, fetchImpl: fetchFrom(assetsV2) },
    );
    await sw2.runEvent("install");

    const fetchedPathsV2 = sw2.fetchCalls.map((c) => c.pathname).sort();
    assert.deepStrictEqual(
      fetchedPathsV2,
      ["/", "/assets/app.1111111111111111.js", "/logo.svg"],
      `expected O(changed) fetches only, got ${JSON.stringify(fetchedPathsV2)}`,
    );
    // New HASHED fetch on v2 omits cache: "no-cache" because a prior cache has the same HEADERS_VERSION
    const hashedFetchV2 = sw2.fetchCalls.find((c) => c.pathname === "/assets/app.1111111111111111.js");
    assert.strictEqual(hashedFetchV2.cache, undefined, `new HASHED fetch with unchanged headers should omit cache: "no-cache", got ${JSON.stringify(hashedFetchV2)}`);
    // Digests on v2:
    //  - 1 for reused HASHED (/static/font.abcdef0123456789.woff2)
    //  - 1 for fetched HASHED (/assets/app.1111111111111111.js)
    //  - 1 for reused FIXED (/favicon.ico)
    //  - 2 for changed FIXED (/logo.svg: 1 check of prior cache mismatch + 1 check of fetched v2)
    // Total = 5 digests
    assert.strictEqual(
      sw2.digestCalls.filter((d) => d.text === "font-bytes-v1").length,
      1,
      "reused HASHED asset must be verified with SHA-256",
    );
    assert.deepStrictEqual(
      sw2.digestCalls.map((d) => d.text).sort(),
      ["<svg>v1</svg>", "<svg>v2</svg>", "console.log('app2');", "font-bytes-v1", "ico-v1"],
      `unexpected digest calls: ${JSON.stringify(sw2.digestCalls)}`,
    );

    // Verify all 6 entries exist in cache v2 with the expected contents
    const cache2 = await caches.open("hermet-sw / deploy0000000002");
    assert.strictEqual(await (await cache2.match(`${ORIGIN}/`)).text(), "<h1>home v2</h1>");
    assert.strictEqual(await (await cache2.match(`${ORIGIN}/about/`)).text(), "<h1>about v1</h1>");
    assert.strictEqual(await (await cache2.match(`${ORIGIN}/static/font.abcdef0123456789.woff2`)).text(), "font-bytes-v1");
    assert.strictEqual(await (await cache2.match(`${ORIGIN}/favicon.ico`)).text(), "ico-v1");
    assert.strictEqual(await (await cache2.match(`${ORIGIN}/logo.svg`)).text(), "<svg>v2</svg>");

    // Verify fetch handler works with PAGES as a Map (offline fallback)
    const sw2Offline = loadSw(
      {
        version: "deploy0000000002",
        headersVersion: "headers000000001",
        pages: [
          ["/", "page-home-v2"],
          ["/about/", "page-about-v1"],
        ],
        hashed: [["/static/font.abcdef0123456789.woff2", sha256Hex("font-bytes-v1")]],
        fixed: [["/favicon.ico", sha256Hex("ico-v1")]],
      },
      {
        caches,
        fetchImpl: async () => {
          throw new Error("offline");
        },
      },
    );
    const offlinePage = await sw2Offline.runEvent("fetch", {
      request: { method: "GET", url: `${ORIGIN}/about/`, headers: new Headers() },
    });
    assert.strictEqual(await offlinePage.text(), "<h1>about v1</h1>");
    console.log("OK  consecutive deploys reuse unchanged entries with O(changed) fetches and SHA-256 verification on reused HASHED");
  }

  // --- Scenario 2b: Corrupt HASHED entry in prior cache fails SHA-256 and is re-fetched ---
  {
    const caches = new MockCaches();
    const prior = await caches.open("hermet-sw / deploy0000000001");
    await prior.put(`${ORIGIN}/assets/corrupt.0123456789abcdef.js`, makeResponse("tampered-bytes"));
    await prior.put(`${ORIGIN}/sw.js?complete`, makeResponse("deploy0000000001", { headers: { "hermet-sw-headers": "headers000000001" } }));

    const swCorrupt = loadSw(
      {
        version: "deploy0000000002",
        headersVersion: "headers000000001",
        pages: [],
        hashed: [["/assets/corrupt.0123456789abcdef.js", sha256Hex("good-bytes")]],
        fixed: [],
      },
      {
        caches,
        fetchImpl: async () => makeResponse("good-bytes"),
      },
    );
    await swCorrupt.runEvent("install");
    assert.strictEqual(swCorrupt.fetchCalls.length, 1, "corrupt HASHED entry in prior cache must be re-fetched");
    const cache2 = await caches.open("hermet-sw / deploy0000000002");
    assert.strictEqual(await (await cache2.match(`${ORIGIN}/assets/corrupt.0123456789abcdef.js`)).text(), "good-bytes");
    console.log("OK  corrupt HASHED entry in prior cache is rejected by SHA-256 and re-fetched");
  }

  // --- Scenario 3: Missing HASHED asset retries once with cache: "no-cache" on SHA-256 mismatch ---
  {
    const caches = new MockCaches();
    // Seed a prior complete cache with matching HEADERS_VERSION so HTTP cache is allowed on the first fetch
    const prior = await caches.open("hermet-sw / deploy0000000001");
    await prior.put(`${ORIGIN}/sw.js?complete`, makeResponse("deploy0000000001", { headers: { "hermet-sw-headers": "headers000000001" } }));
    let attempts = 0;
    const swRetry = loadSw(
      {
        version: "deploy0000000003",
        headersVersion: "headers000000001",
        pages: [],
        hashed: [["/assets/mod.0123456789abcdef.js", sha256Hex("good-js")]],
        fixed: [],
      },
      {
        caches,
        fetchImpl: async (_url, init) => {
          attempts++;
          if (attempts === 1) {
            assert.strictEqual(init.cache, undefined, "first HASHED fetch should allow HTTP cache");
            return makeResponse("stale-corrupt-js");
          }
          assert.strictEqual(init.cache, "no-cache", "retry HASHED fetch must use cache: 'no-cache'");
          return makeResponse("good-js");
        },
      },
    );
    await swRetry.runEvent("install");
    assert.strictEqual(attempts, 2);
    const cache3 = await caches.open("hermet-sw / deploy0000000003");
    assert.strictEqual(await (await cache3.match(`${ORIGIN}/assets/mod.0123456789abcdef.js`)).text(), "good-js");
    console.log("OK  missing HASHED asset retries once with cache: 'no-cache' on SHA-256 mismatch");
  }

  // --- Scenario 4: Upgrade from older Hermet SW cache (no hermet-sw-headers, global VERSION) ---
  {
    const caches = new MockCaches();
    const legacy = await caches.open("hermet-sw / oldglobal0000001");
    await legacy.put(`${ORIGIN}/`, makeResponse("<h1>old</h1>", { headers: { "hermet-sw-version": "oldglobal0000001" } }));
    await legacy.put(`${ORIGIN}/assets/a.0123456789abcdef.js`, makeResponse("js-a"));
    await legacy.put(`${ORIGIN}/logo.svg`, makeResponse("<svg/>"));
    await legacy.put(`${ORIGIN}/sw.js?complete`, makeResponse("oldglobal0000001")); // no hermet-sw-headers

    const swUpgrade = loadSw(
      {
        version: "deploy0000000004",
        headersVersion: "headers000000001",
        pages: [["/", "page-home-new"]],
        hashed: [["/assets/a.0123456789abcdef.js", sha256Hex("js-a")]],
        fixed: [["/logo.svg", sha256Hex("<svg/>")]],
      },
      {
        caches,
        fetchImpl: async (url) => {
          const p = new URL(url).pathname;
          if (p === "/") return makeResponse("<h1>new</h1>", { headers: { "hermet-sw-version": "page-home-new" } });
          if (p === "/assets/a.0123456789abcdef.js") return makeResponse("js-a");
          if (p === "/logo.svg") return makeResponse("<svg/>");
          return makeResponse("", { status: 404 });
        },
      },
    );
    await swUpgrade.runEvent("install");
    assert.strictEqual(swUpgrade.fetchCalls.length, 3, "upgrade from legacy cache must re-fetch all entries");
    console.log("OK  upgrade from older Hermet cache safely falls back to network fetches");
  }

  // --- Scenario 5: Incomplete prior cache (no COMPLETE marker) is ignored ---
  {
    const caches = new MockCaches();
    const partial = await caches.open("hermet-sw / partial000000001");
    await partial.put(`${ORIGIN}/`, makeResponse("<h1>partial</h1>", { headers: { "hermet-sw-version": "page-home-v1" } }));
    await partial.put(`${ORIGIN}/assets/a.0123456789abcdef.js`, makeResponse("js-a"));
    // No COMPLETE marker

    const sw = loadSw(
      {
        version: "deploy0000000005",
        headersVersion: "headers000000001",
        pages: [["/", "page-home-v1"]],
        hashed: [["/assets/a.0123456789abcdef.js", sha256Hex("js-a")]],
        fixed: [],
      },
      {
        caches,
        fetchImpl: async (url) => {
          const p = new URL(url).pathname;
          if (p === "/") return makeResponse("<h1>fresh</h1>", { headers: { "hermet-sw-version": "page-home-v1" } });
          if (p === "/assets/a.0123456789abcdef.js") return makeResponse("js-a");
          return makeResponse("", { status: 404 });
        },
      },
    );
    await sw.runEvent("install");
    assert.strictEqual(sw.fetchCalls.length, 2, "incomplete prior cache must be ignored");
    console.log("OK  incomplete prior cache without COMPLETE marker is ignored");
  }

  // --- Scenario 6: HEADERS_VERSION change re-fetches all HASHED and FIXED assets ---
  {
    const caches = new MockCaches();
    const prior = await caches.open("hermet-sw / deploy0000000001");
    await prior.put(`${ORIGIN}/`, makeResponse("<h1>home</h1>", { headers: { "hermet-sw-version": "page-home-v1" } }));
    await prior.put(`${ORIGIN}/assets/a.0123456789abcdef.js`, makeResponse("js-a", { headers: { "x-old": "1" } }));
    await prior.put(`${ORIGIN}/logo.svg`, makeResponse("<svg/>", { headers: { "x-old": "1" } }));
    await prior.put(`${ORIGIN}/sw.js?complete`, makeResponse("deploy0000000001", { headers: { "hermet-sw-headers": "headers000000001" } }));

    const swHdrChange = loadSw(
      {
        version: "deploy0000000006",
        headersVersion: "headers000000002", // changed!
        pages: [["/", "page-home-v1"]],
        hashed: [["/assets/a.0123456789abcdef.js", sha256Hex("js-a")]],
        fixed: [["/logo.svg", sha256Hex("<svg/>")]],
      },
      {
        caches,
        fetchImpl: async (url) => {
          const p = new URL(url).pathname;
          if (p === "/assets/a.0123456789abcdef.js") return makeResponse("js-a", { headers: { "x-new": "1" } });
          if (p === "/logo.svg") return makeResponse("<svg/>", { headers: { "x-new": "1" } });
          return makeResponse("", { status: 404 });
        },
      },
    );
    await swHdrChange.runEvent("install");
    const fetched = swHdrChange.fetchCalls.map((c) => c.pathname).sort();
    assert.deepStrictEqual(fetched, ["/assets/a.0123456789abcdef.js", "/logo.svg"]);
    for (const call of swHdrChange.fetchCalls) {
      assert.strictEqual(
        call.cache,
        "no-cache",
        `when HEADERS_VERSION changed, ${call.pathname} must revalidate with cache: "no-cache", got ${JSON.stringify(call)}`,
      );
    }
    const cache6 = await caches.open("hermet-sw / deploy0000000006");
    assert.strictEqual((await cache6.match(`${ORIGIN}/assets/a.0123456789abcdef.js`)).headers.get("x-new"), "1");
    assert.strictEqual((await cache6.match(`${ORIGIN}/logo.svg`)).headers.get("x-new"), "1");
    console.log("OK  HEADERS_VERSION change re-fetches HASHED and FIXED assets with cache: 'no-cache' while reusing unchanged pages");
  }

  // --- Scenario 6b: Multi-generation oscillation (A: headers X without target, B: headers Y with target, C: headers X) ---
  {
    const caches = new MockCaches();
    // Prior complete cache A with HEADERS_VERSION = X (does not contain the target HASHED file)
    const cacheA = await caches.open("hermet-sw / deploy000000000A");
    await cacheA.put(`${ORIGIN}/sw.js?complete`, makeResponse("deploy000000000A", { headers: { "hermet-sw-headers": "headers-X" } }));
    // Prior complete cache B with HEADERS_VERSION = Y (contains the target HASHED file with headers Y)
    const cacheB = await caches.open("hermet-sw / deploy000000000B");
    await cacheB.put(`${ORIGIN}/assets/target.0123456789abcdef.js`, makeResponse("target-js", { headers: { "x-headers-gen": "Y" } }));
    await cacheB.put(`${ORIGIN}/sw.js?complete`, makeResponse("deploy000000000B", { headers: { "hermet-sw-headers": "headers-Y" } }));

    // Deploy C with HEADERS_VERSION = X containing the target HASHED file.
    // Simulate an HTTP cache that would serve stale headers Y if cache: "no-cache" were omitted,
    // and fresh headers X when revalidated with cache: "no-cache".
    const swC = loadSw(
      {
        version: "deploy000000000C",
        headersVersion: "headers-X",
        pages: [],
        hashed: [["/assets/target.0123456789abcdef.js", sha256Hex("target-js")]],
        fixed: [],
      },
      {
        caches,
        fetchImpl: async (url, init) => {
          const p = new URL(url).pathname;
          if (p === "/assets/target.0123456789abcdef.js") {
            const gen = init.cache === "no-cache" ? "X" : "Y";
            return makeResponse("target-js", { headers: { "x-headers-gen": gen } });
          }
          return makeResponse("", { status: 404 });
        },
      },
    );
    await swC.runEvent("install");
    assert.strictEqual(swC.fetchCalls.length, 1, `expected 1 fetch on Deploy C, got ${JSON.stringify(swC.fetchCalls)}`);
    assert.strictEqual(swC.fetchCalls[0].pathname, "/assets/target.0123456789abcdef.js");
    assert.strictEqual(
      swC.fetchCalls[0].cache,
      "no-cache",
      `Deploy C must fetch with cache: "no-cache" when another prior cache has different HEADERS_VERSION, got ${JSON.stringify(swC.fetchCalls[0])}`,
    );
    const cacheC = await caches.open("hermet-sw / deploy000000000C");
    const storedTarget = await cacheC.match(`${ORIGIN}/assets/target.0123456789abcdef.js`);
    assert.strictEqual(
      storedTarget.headers.get("x-headers-gen"),
      "X",
      `Deploy C must store response carrying headers X, got ${storedTarget.headers.get("x-headers-gen")}`,
    );
    console.log("OK  multi-generation HEADERS_VERSION oscillation revalidates HASHED file with cache: 'no-cache' and stores headers X");
  }

  // --- Scenario 7: Fetch failure deletes only new partial cache and keeps prior cache intact ---
  {
    const caches = new MockCaches();
    const prior = await caches.open("hermet-sw / deploy0000000001");
    await prior.put(`${ORIGIN}/`, makeResponse("<h1>home</h1>", { headers: { "hermet-sw-version": "page-home-v1" } }));
    await prior.put(`${ORIGIN}/sw.js?complete`, makeResponse("deploy0000000001", { headers: { "hermet-sw-headers": "headers000000001" } }));

    const swFail = loadSw(
      {
        version: "deploy0000000007",
        headersVersion: "headers000000001",
        pages: [
          ["/", "page-home-v1"],
          ["/broken/", "page-broken-v1"],
        ],
        hashed: [],
        fixed: [],
      },
      {
        caches,
        fetchImpl: async () => makeResponse("boom", { status: 500 }),
      },
    );
    await assert.rejects(() => swFail.runEvent("install"), /not stored \(status 500\)/);
    assert.deepStrictEqual(await caches.keys(), ["hermet-sw / deploy0000000001"]);
    console.log("OK  fetch failure deletes only the new partial cache and keeps prior complete cache intact");
  }

  // --- Scenario 11: one version for all stored pages, and going between that and a version each ---
  {
    const caches = new MockCaches();
    const font = { body: "font-bytes" };
    const logo = (text) => ({ body: `<svg>${text}</svg>` });
    const files = (logoText) => ({
      hashed: [["/static/font.abcdef0123456789.woff2", sha256Hex(font.body)]],
      fixed: [["/logo.svg", sha256Hex(logo(logoText).body)]],
    });
    // What the server answers: each page with the version header of the rule that matches it
    const site = (versions, logoText, bodies = {}) => {
      const map = { "/static/font.abcdef0123456789.woff2": font, "/logo.svg": logo(logoText) };
      for (const [path, version] of versions) map[path] = { body: bodies[path] || `<h1>${path}</h1>`, headers: { "hermet-sw-version": version } };
      return async (url) => {
        const item = map[new URL(url).pathname];
        return item ? makeResponse(item.body, { headers: item.headers || {} }) : makeResponse("not found", { status: 404 });
      };
    };
    const paths = ["/", "/a/", "/b/"];
    const each = paths.map((p, i) => [p, `page-own-${i}`]);
    const one = (version) => paths.map((p) => [p, version]);
    const pagesFetched = (sw) => sw.fetchCalls.filter((c) => paths.includes(c.pathname));
    // Each version becomes active after its installation, as in a browser once the pages of the version before are
    // closed: the caches of the versions before are deleted then
    const stored = async (name, p) => (await (await caches.open(name)).match(`${ORIGIN}${p}`)).headers.get("hermet-sw-version");

    // Deploy 1: a version each
    const sw1 = loadSw({ version: "deploy00000000a1", headersVersion: "headers00000000a", pages: each, ...files("1") }, { caches, fetchImpl: site(each, "1") });
    await sw1.runEvent("install");
    await sw1.runEvent("activate");
    assert.strictEqual(sw1.fetchCalls.length, 5);

    // Deploy 2: one version. No stored copy carries it, so every page is fetched (revalidated); the files are reused
    const sw2 = loadSw({ version: "deploy00000000a2", headersVersion: "headers00000000a", pages: one("pages-one-1"), ...files("1") }, { caches, fetchImpl: site(one("pages-one-1"), "1") });
    await sw2.runEvent("install");
    await sw2.runEvent("activate");
    assert.deepStrictEqual(sw2.fetchCalls.map((c) => c.pathname).sort(), ["/", "/a/", "/b/"], JSON.stringify(sw2.fetchCalls));
    assert.ok(pagesFetched(sw2).every((c) => c.cache === "no-cache"), JSON.stringify(sw2.fetchCalls));
    for (const p of paths) assert.strictEqual(await stored("hermet-sw / deploy00000000a2", p), "pages-one-1");

    // Deploy 3: one version, no page changed, another file changed: no page is fetched
    const sw3 = loadSw({ version: "deploy00000000a3", headersVersion: "headers00000000a", pages: one("pages-one-1"), ...files("2") }, { caches, fetchImpl: site(one("pages-one-1"), "2") });
    await sw3.runEvent("install");
    await sw3.runEvent("activate");
    assert.deepStrictEqual(sw3.fetchCalls.map((c) => c.pathname), ["/logo.svg"], JSON.stringify(sw3.fetchCalls));
    for (const p of paths) assert.strictEqual(await stored("hermet-sw / deploy00000000a3", p), "pages-one-1");

    // Deploy 4: one version, the HTML or the policy of one page changed: the one version is another, and every page is
    // fetched again, the changed one with its new contents
    const sw4 = loadSw({ version: "deploy00000000a4", headersVersion: "headers00000000a", pages: one("pages-one-2"), ...files("2") }, { caches, fetchImpl: site(one("pages-one-2"), "2", { "/a/": "<h1>/a/ edited</h1>" }) });
    await sw4.runEvent("install");
    await sw4.runEvent("activate");
    assert.deepStrictEqual(sw4.fetchCalls.map((c) => c.pathname).sort(), ["/", "/a/", "/b/"], JSON.stringify(sw4.fetchCalls));
    const edited = await (await caches.open("hermet-sw / deploy00000000a4")).match(`${ORIGIN}/a/`);
    assert.strictEqual(await edited.text(), "<h1>/a/ edited</h1>");

    // A page still answered with the version of before (the deploy has not reached it yet) is not stored, and the
    // version is not installed: the caches of before stay
    const before = await caches.keys();
    const swLate = loadSw({ version: "deploy00000000a5", headersVersion: "headers00000000a", pages: one("pages-one-3"), ...files("2") }, { caches, fetchImpl: site(one("pages-one-2"), "2") });
    await assert.rejects(() => swLate.runEvent("install"), /not of version pages-one-3/);
    assert.deepStrictEqual(await caches.keys(), before);

    // Deploy 6: back to a version each. The stored copies carry the one version, so every page is fetched
    const sw6 = loadSw({ version: "deploy00000000a6", headersVersion: "headers00000000a", pages: each, ...files("2") }, { caches, fetchImpl: site(each, "2") });
    await sw6.runEvent("install");
    await sw6.runEvent("activate");
    assert.deepStrictEqual(sw6.fetchCalls.map((c) => c.pathname).sort(), ["/", "/a/", "/b/"], JSON.stringify(sw6.fetchCalls));
    for (const [p, version] of each) assert.strictEqual(await stored("hermet-sw / deploy00000000a6", p), version);
    // And from there, a deploy that changes one page fetches that page alone
    const changed = each.map(([p, v]) => [p, p === "/b/" ? "page-own-b2" : v]);
    const sw7 = loadSw({ version: "deploy00000000a7", headersVersion: "headers00000000a", pages: changed, ...files("2") }, { caches, fetchImpl: site(changed, "2") });
    await sw7.runEvent("install");
    await sw7.runEvent("activate");
    assert.deepStrictEqual(sw7.fetchCalls.map((c) => c.pathname), ["/b/"], JSON.stringify(sw7.fetchCalls));
    console.log("OK  one version for all stored pages: reuse while no page changes, every page fetched when one does, and both ways between that and a version each");
  }

  console.log("\nAll sw_reuse checks passed");
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
