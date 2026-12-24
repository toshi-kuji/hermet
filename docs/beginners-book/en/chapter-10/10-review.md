## Chapter 10 review — What a stopped clock taught us

In this chapter we embedded a generation timestamp in `/clock` inside the `clock` project and switched manifest cache settings to observe response headers and caching behavior directly.

### Comparing the three caching strategies and verification steps

Without changing `clock::load`, we switched the `/clock` route in `src/manifest.rs` across three settings. Local `hermet dev` observations compare as follows (right column lists `x-hermet-shared-renderer-cache-control` followed by `x-hermet-shared-renderer-cache`):

| What the bookstore wants | Setting we used locally | When we open it again | Key header values |
|---|---|---|---|
| Make it every time | `.cache(Cache::None)` | Read the clock again | `no-cache`, no result line |
| The same HTML is fine within a minute | `.cache(Cache::Ttl(60))` | If a valid cache entry exists, show its time | `public, max-age=60`, `MISS` → `HIT` |
| The same content is fine until we publish again | `.until_deploy()` | If a valid cache entry for the same version exists, show its time | `public, max-age=31536000`, `MISS` → `HIT` |

Two behaviors differ in production compared with local `hermet dev`:

- `Cache::None` routes still include `x-hermet-shared-renderer-cache` and may report statuses such as `EXPIRED` when regenerated.
- Deploying bumps the version in the cache key for all routes—including `Cache::Ttl`—so every route starts fresh after deploy.

Across all three settings, browser-facing HTML headers remain `Cache-Control: private, no-store`; the only resource served from the browser cache in this chapter was the hashed script `counter.*.js` (`(memory cache)` in “Size”).

When debugging caching, confirm you sent a new reload request and separate three response headers:

- `Cache-Control`: Whether the browser may cache the response.
- `x-hermet-shared-renderer-cache-control`: Policy emitted by the Shared Renderer for the edge cache.
- `x-hermet-shared-renderer-cache`: Whether the edge cache returned `HIT` or `MISS` (omitted locally for `Cache::None`).

### Check your understanding

1. A single `/clock` response contains both `Cache-Control: private, no-store` and `x-hermet-shared-renderer-cache: HIT`. Did the browser violate the caching directive?
2. You receive `200 OK` together with `MISS`. Does that mean the clock file was missing?
3. A page with a 10-second TTL is first rendered at 12:00:00. Requests arrive at the same location 6 seconds and 12 seconds later (no early eviction; ignore render/network latency). What timestamp appears each time?
4. You leave `/clock` (10-second TTL) open and untouched for 20 seconds. Does the displayed time change twice?
5. You update a book page to read its release date from a database. Can it keep using `.until_deploy()`?
6. You edit the template of a `.cache(Cache::Ttl(3600))` route and deploy. Will a cached copy created 10 minutes before deploy keep appearing for another 50 minutes?

### Answers and explanations

#### 1. Browser cache vs. edge cache

The browser obeyed the directive. `Cache-Control: private, no-store` forbids browser caching, whereas `x-hermet-shared-renderer-cache: HIT` reports a hit in the edge cache between Gate and Shared Renderer. Even a first-time visitor with an empty browser cache gets a `HIT` when the edge cache is warm.

#### 2. 200 OK vs. MISS

The page was served successfully. `200 OK` means the request succeeded; `MISS` means the edge cache had no valid entry, so the Shared Renderer ran `clock::load` to build the page.

#### 3. Creation-based TTL expiration

At 6 seconds: `12:00:00` (`HIT`). At 12 seconds: `12:00:12` (`MISS`, or `EXPIRED` in production). TTL counts 10 seconds from creation time and is not extended by the hit at 6 seconds (4 seconds remain). The request at 12 seconds triggers regeneration.

#### 4. Open tabs do not auto-update

No. Neither TTL expiration nor another user triggering regeneration pushes updates to already-open browser tabs. The browser keeps showing the HTML it already received until reloaded.

#### 5. Database reads and .until_deploy()

No. Database values can change without a deployment, breaking the assumption behind `.until_deploy()`. Hermet enforces this by disallowing `.until_deploy()` on routes whose `load()` takes a context that can read a database (`context::Page`). Use `Cache::None` for immediate updates or `Cache::Ttl(...)` when short staleness is acceptable.

#### 6. Versioned cache keys on deploy

No. Deploying changes the site version in the cache key for `Cache::Ttl` routes as well, so the first request after deploy renders with the updated template. Both `Cache::Ttl(3600)` and `.until_deploy()` reset on deploy; they differ in whether elapsed time also triggers regeneration between deployments.

### Key terms

| First seen | Term | What to remember |
|---|---|---|
| 10-2 | `worker::Date::now()` | Reads the current date and time in the Workers runtime |
| 10-2 | `.cache(Cache::None)` | Renders fresh in the Shared Renderer on every request without reusing edge cache |
| 10-2 | UTC | Coordinated Universal Time, the global reference clock (9 hours behind JST) |
| 10-3 | Browser cache | Local browser storage that reuses saved HTTP responses |
| 10-3 | Response header | Metadata attached to a response body describing how to handle it |
| 10-3 | `Cache-Control` | Header specifying whether and how a response may be cached |
| 10-3 | `private` | Disallows storage in shared caches used by multiple users |
| 10-3 | `no-store` | Disallows storing the response in any cache for subsequent requests |
| 10-3 | `x-hermet-shared-renderer-cache-control` | Header recording the cache directive emitted by the Shared Renderer |
| 10-3 | `no-cache` | Requires revalidation with the origin before reuse (does not forbid storage) |
| 10-3 | `immutable` | Declares file contents will not change before expiration, skipping revalidation |
| 10-3 | `(memory cache)` | DevTools “Size” indicator showing the response came from browser cache |
| 10-4 | Edge cache | Shared cache at a Cloudflare edge location near users |
| 10-4 | TTL | Duration a cached entry is considered fresh (Time To Live) |
| 10-4 | `public` | Allows storage in shared caches |
| 10-4 | `max-age` | Specifies freshness duration in seconds |
| 10-6 | `x-hermet-shared-renderer-cache` | Header where Gate copies the edge cache lookup status (`cf-cache-status`) |
| 10-6 | `MISS` | No valid cached entry; request reached the Shared Renderer |
| 10-6 | `HIT` | Valid cached entry found and returned without calling the Shared Renderer |
| 10-6 | `EXPIRED` | Production status when an expired entry is regenerated by the Shared Renderer |
| 10-7 | Expiration time | Moment when a cached entry stops being reusable as-is |
| 10-8 | Cache key | Identifier used to look up cached entries, including the site version |

### On to the next chapter

Your `bookshop/clock` project now has `/clock` set to `.until_deploy()` with the local server stopped.

So far, caching applied to whole pages. In the next chapter, we use Server Islands to keep the outer page cached while rendering specific dynamic parts (such as per-visit timestamps) fresh on every request.

Next up — Chapter 11 — Making one part of a page dynamic
