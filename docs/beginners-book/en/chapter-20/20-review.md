## Chapter 20 review — What time does the reading group start?

“I just checked the bookstore’s bulletin board, and it still says 2 p.m.”

When Aki checked with the caller, the customer had already reloaded twice—and was viewing `/today`, not `/board`. Because the previous save had redirected to `/wait` (“We haven’t confirmed the update on the board yet”), the purge had not completed immediately; `/board` happened to expire first and rebuilt with 3 p.m., while `/today` still had remaining TTL and served 2 p.m. until its own TTL expired less than a minute later.

### Checklist for diagnosing cache mismatches

When saved data and rendered output disagree, check these six points to isolate the cause:

| Question | What to inspect |
|---|---|
| What is currently saved in the DB? | Direct query of row `id = 1` in `notices` |
| Which URL served stale output? | The page path and response body after reloading |
| Was the response served from cache? | `x-hermet-shared-renderer-cache` (`HIT` / `MISS`) for that request |
| What was targeted for purging? | `Purge::Page` or `Purge::Tag` call inside `save` |
| Was the purge request accepted? | Return value (`PurgeOutcome`) of `deps.purge` |
| Did the visitor receive the update? | Response body when the visitor reloads the page |

Whenever you design a page that reads a database row, decide at the same time which pages must rebuild when that row changes and express that dependency as a cache tag (such as `notice`) in `manifest.rs`.

### Check your understanding

1. After updating the notice to 3 p.m., reloading `/board` still shows 2 p.m. Which two records should you check before assuming the save failed?
2. If you purge the cache before updating D1, what can happen if another visitor requests the page in between?
3. Even though `/board` and `/today` both use `notice::read`, why does `/today` stay stale after calling `Purge::Page` for `/board`?
4. When adding a third page (`Cache::Ttl(60)`) that shows the same notice while `save` already uses `Purge::Tag`, what configuration and verification steps are required?
5. If `deps.purge` returns `Ok(PurgeOutcome::Skipped)`, should you tell the editor the save failed, and where should you redirect them?
6. If reloading both pages right after saving locally shows the new time, can you conclude that a distant user’s already-open tab in production also updates right after saving?
7. In an app storing books in D1, you `INSERT` row `id = 3` and immediately open `/books/3`, getting `404`. What is a likely cause?

### Answers and explanations

1. Check the direct D1 query via `hermet dev d1` for `id = 1` and the reloaded `/board` response (body and `x-hermet-shared-renderer-cache`). If D1 has 3 p.m. while `/board` returns 2 p.m. with `HIT`, the save succeeded and a stale cache entry was served.
2. A request arriving while the cache is empty reads the old 2 p.m. value from D1 and re-caches it. Updating D1 to 3 p.m. immediately afterward leaves the newly cached 2 p.m. page active until TTL expires.
3. `Purge::Page` targets a specific URL path rather than a handler function, so `/today` is unaffected and keeps serving its cached entry.
4. Add `.tags(|_| vec![String::from("notice")])` to the new page in `manifest.rs`. Verify by confirming a `HIT` on the new page, updating the notice, and reloading all three pages before TTL expiry to confirm `MISS` and the new message.
5. Do not report a save failure—the D1 update succeeded. `Skipped` means the environment (`wrangler dev`) has no purge mechanism. Redirect to `/wait` with a link to `/edit` to inspect the saved text.
6. No. Already-open tabs never update until reloaded, and while local in-memory purges take effect immediately, production Cloudflare purges can take several seconds to over ten seconds to propagate globally.
7. Someone likely requested `/books/3` shortly before the insert, caching a `404` response (60 seconds by default, configurable with `.not_found_ttl()`). Purging `/books/3` via `Purge::Page` or `book:3` via `Purge::Tag` after inserting clears it immediately.

### Key terms

| First seen | Term | Summary |
|---|---|---|
| 20-1 | `Shared::first` | Method reading the first matching row from shared D1 into `Option<T>` |
| 20-3 | Purge | Explicitly removing/invalidating unexpired entries from a cache |
| 20-3 | `Deps::purge` | Method requesting a purge of the Shared Renderer cache |
| 20-3 | `Purge` | Enum specifying purge targets (by path or tag) |
| 20-3 | `PurgeOutcome` | Enum representing the outcome of a purge request |
| 20-4 | `Purge::Page` | Variant targeting a single URL path for purging |
| 20-4 | `PurgeOutcome::Done` | Variant indicating the purge request was accepted (does not confirm global propagation in production) |
| 20-4 | Wildcard | The `_` pattern in `match` that matches any value without binding it |
| 20-5 | Cache tag | Identifier attached to cached pages so related entries can be purged together |
| 20-5 | `.tags()` | Method registering a function/closure that returns cache tags for a page |
| 20-5 | Closure | Inline anonymous function that can use values from its surrounding scope |
| 20-5 | `Purge::Tag` | Variant purging all cached entries carrying a given cache tag |
| 20-5 | `.not_found_ttl()` | Method setting how many seconds 404 responses are cached (default 60s) |
| 20-6 | `RateLimited` | `PurgeOutcome` variant indicating the purge request was rejected by rate limits |
| 20-6 | `Skipped` | `PurgeOutcome` variant indicating purging was skipped because the environment lacks a purge mechanism (`wrangler dev`) |
| 20-6 | `Queued` | `PurgeOutcome` variant indicating a deferred purge was enqueued for later retry |

### On to the next chapter

In this chapter, we stored a single notice in `id = 1` of the `notices` table. When you only need to look up small configuration values or short text snippets by name (such as “This week’s feature”), a key-value store is simpler than defining a relational table.

In the next chapter, we use Cloudflare KV to read and write small pieces of data by key name.

Next up — Chapter 21 — Storing small pieces of data in KV
