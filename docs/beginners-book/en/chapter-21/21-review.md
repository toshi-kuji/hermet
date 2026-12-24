## Chapter 21 review — Replacing a single line

On Monday morning, you swap the weekly notice card at the entrance of Hidamari Books. Removing last week’s card and inserting this week’s immediately updates the line the next visitor reads.
In our local bookstore project, that single swap corresponded to one `hermet dev kv ... put` command. Here we review the full flow from KV writes to page rendering, caching, and choosing between KV and D1.

### From KV writes to page rendering

- **Bindings and keys**: We bound the `NOTICES` namespace in `cloudflare.rs` and stored the announcement under the `banner` key. Because keys are case-sensitive, both the binding name and key name must match exactly.
- **Reading as shared data**: We registered `.shared_kv(NOTICES)` in `src/manifest.rs` (scoped to the entire `App` and namespace) and read `banner` in `/notice` via `ctx.shared().kv_text(NOTICES, "banner")`.
- **Missing keys vs. read errors**: When a key is missing or expired, `/notice` returns HTTP `200` with a fallback message. When the KV read itself fails, `?` propagates an error so Hermet returns an uncached HTTP `500`.
- **Local persistence**: Your local `bookshop/banner` project currently has `/notice` set back to `Cache::None`, the short story collections notice saved in `banner` without a TTL, and the server stopped. KV values persist across restarts in `.hermet/dev/default/state` (shown on the `Storage:` line).

When troubleshooting locally, use CLI `list` and `get` to inspect KV state and compare it against browser responses.

### Caching and eventual consistency

- **Page cache**: With `Cache::Ttl(300)`, requests returning `x-hermet-shared-renderer-cache: HIT` skip `load` and continue serving cached HTML even after KV is updated.
- **Eventual consistency and purges**: In Cloudflare production, KV’s own edge cache (60-second default) sits beneath the page cache. Purging a page immediately after writing to KV can still recache a stale value if KV propagation has not finished, so use KV for data that tolerates brief delay.
- **Production writes**: While this chapter used CLI commands for writes, production sites update KV from an admin form handler or a scheduled job (covered in Chapter 23).

### Check your understanding

1. In `hermet dev kv NOTICES get banner`, what do you change to read a different key? What do you change to put a new message under the same key?
2. You put up the bookmark notice with `--ttl 60`. A little over a minute later, a local `get` gives you `Failed: no such key`. Should `/notice` give you a 404 too?
3. You see travel writing with `get` in the editing terminal and short story collections in the browser. The page the browser received is marked `HIT`. Can you tell from this result that KV returned an old value while we made the page?
4. Aki used to say, “All I need is this week’s notice.” Now it’s “I’d like people to be able to read all of last month’s notices in date order.” Where would you start changing our approach?
5. Aki is also interested in keeping track of available seats for the reading group in KV. What problem arises if two people see the same last seat?
6. When you open `/notice`, neither the strip nor the store name appears. You get a page that just says “Something went wrong.” `hermet check --full` passed. Where do you look before putting the notice back in KV?

### Answers and explanations

1. To read another key in the same namespace, replace `banner` at the end with the target key name. To update `banner`, change `get` to `put` and pass the new string after `banner`. If you need to keep the previous value, store history before overwriting.
2. No. The page itself remains available after expiration; the final implementation returns HTML containing “There are no notices right now.” with HTTP `200`. If the KV read itself fails, the page returns HTTP `500`, not `404` or `200`.
3. No. `HIT` means the response came directly from an existing page cache entry, so neither `load` nor a KV read executed for that request.
4. Stop overwriting a single key and retain historical notices on write. Storing one row per notice (with date and text) in a D1 table lets you filter last month’s rows with `WHERE` and sort with `ORDER BY` (KV’s `list` is a local CLI command and is unavailable from page code).
5. Both requests can read `1` before either writes, resulting in double-booking. Separate the public banner from a conditional update (such as in D1) that verifies availability and claims the seat atomically before confirming.
6. Check the server terminal log. If it shows `load /notice: Shared: NOTICES is not a shared-data KV declared with App::shared_kv`, `.shared_kv(NOTICES)` is missing from `src/manifest.rs`. `hermet check --full` does not catch this omission, and runtime reads fail with HTTP `500`.

### Key terms

| First seen | Term | Memory aid |
|---|---|---|
| 21-1 | Banner | Strip across a page to draw attention to an announcement |
| 21-1 | Workers KV | Cloudflare service for storing a value under a key and retrieving it with that same key |
| 21-2 | KV namespace | Place to keep a collection of KV key-value pairs |
| 21-2 | `Kv` | Type for a name that connects to KV in our configuration |
| 21-3 | `hermet dev kv` | Command for working with the KV of a site running locally |
| 21-3 | `put` (KV) | Save a value under the specified key |
| 21-3 | `get` (KV) | Read the value under the specified key |
| 21-3 | `list` (KV) | List the keys in the specified namespace. Used in a local command |
| 21-3 | `delete` (KV) | Remove the specified key and its value |
| 21-4 | `kv_text` | Method on `Shared` to read an item in the specified KV as a string |
| 21-4 | `.shared_kv` | Registers a KV that `Shared` may read for the whole `App` |
| 21-5 | `--ttl` | Here, an option specifying the lifetime in seconds of a value written to KV. At least 60 seconds |
| 21-6 | Eventual consistency | Reads in different places can disagree right after a change but eventually agree if there are no further updates |

### On to the next chapter

In this chapter, we stored and served a single line of text with KV. In Chapter 22, we use **Cloudflare R2** object storage to store and serve binary files such as book cover images.

Next up — Chapter 22 — Storing files in R2
