## Chapter 30 review — One more book for the group

Even when Tanaka and Suzuki clicked from separate seats at almost the same instant, both books were recorded in the morning reading group’s total without loss. When Aki opens the page afterward, the full total is displayed. This review summarizes the Durable Objects request path and key design principles from Chapter 30.

### Request flow and file responsibilities

In `bookshop/counter`, a relative increment (`+1`) flows through the files as follows:

| File / function | Responsibility |
|---|---|
| `src/pages/home.html` | Submits a POST to `/add` without sending a count value |
| `src/manifest.rs` | Routes `POST /add` to `home::add` |
| `src/pages/home.rs` | Passes `Method::Post` to `call` for increments and `Method::Get` for reads |
| `cloudflare.rs` | Binds `COUNTER` to the `Tally` Durable Object namespace |
| `call` in `src/tally.rs` | Selects the `morning` instance from the namespace and sends an internal request |
| `fetch` in `src/tally.rs` | Reads `"count"` from per-instance storage; on POST, increments and writes it back; returns HTTP 200 |

After the write succeeds, the browser follows the 303 redirect to `GET /`, where the Server Island (`home::read`) fetches the latest count. The bottom two rows execute entirely inside the Worker runtime, routing clicks from Tokyo or Osaka to the single `morning` instance.

### Comparing counters across Chapters 12, 19, and 30

Adding this chapter’s counter to the comparison table from Chapters 12 and 19:

| Counter | Whose screen updates? | What changes? | Where is the count stored? |
|---|---|---|---|
| Chapter 12 — Counting button | Only the tab where the user clicked | Displayed book count in that tab | Local tab variable only (not shared with server, other tabs, or reloads) |
| Chapter 19 — Done button | Clicker on returning to list; others on page reload | Unfinished task list and completed count | `tasks` table in D1 (persists across tabs and restarts) |
| Chapter 30 — Shared counter | Clicker on returning to `/`; others on reload (each sees the total at that instant) | Morning reading group’s total book count | Dedicated storage of the single `morning` `Tally` instance (key `"count"`). Concurrent clicks add without loss and all screens read the same value |

Compared to Chapter 19, multiple users can now update the exact same number concurrently without lost updates. What remains is pushing updates automatically to open screens without a manual reload—covered in Chapter 31.

### Check your understanding

1. If two screens showing `7` both send “Set to 8” at the same time, one book is lost even if the server processes requests serially. What should the clients send instead?
2. You change the page heading to “Evening reading group” and click the button. Which instance’s count increases?
3. If `storage.get("count")` returns a read error, is it safe to treat the value as `0` and record the next book?
4. What problem occurs under concurrent clicks if you insert an external HTTP `.await` between `storage.get` and `storage.put`?
5. Starting from `10`, both windows click once and both display `12`. Does the absence of `11` prove that someone clicked twice?
6. If the same user clicks twice for the same book, can the current implementation detect and ignore the duplicate click?
7. In production, if users in Tokyo and Osaka click the morning group button at the same time, could separate `morning` `Tally` instances be created at nearby data centers and count separately?

### Answers and explanations

#### 1 Send a relative operation (“add one”)

Clients must send only the intent to add one, letting the server run read → increment → write serially on the same storage. Sending a client-computed `8` loses a book regardless of arrival order.

#### 2 The morning (`morning`) instance increases

Instance routing depends solely on the name passed to `get_by_name`, not the HTML heading. As long as `get_by_name("morning")` is called, the `morning` count increases.

#### 3 No

A read error (`Err`) means storage could not be read, not that no value exists. Default to `0` only when the read succeeds and returns `None` (key not present).

#### 4 Input gating yields, enabling lost updates

While awaiting an external network call, another request can interleave and read the stale count. Complete any external API call before running `storage.get` → increment → `storage.put` consecutively.

#### 5 No

Both `POST /add` requests may have completed before either browser’s post-redirect `GET /` ran, so both screens read `12` directly. Consistent `12` after reload matches `10 + 2`.

#### 6 No

The form sends only an anonymous `+1` request with no client-generated request ID or book identity, so duplicate clicks cannot be distinguished.

#### 7 No

Within one namespace, `morning` resolves to a single globally unique Durable Object across all of Cloudflare. Unlike edge cache or KV, it is not replicated; all requests route to the single instance created near the first caller.

### Key terms

#### Concurrency and Durable Objects fundamentals

| First seen | Term | Summary |
|---|---|---|
| 30-1 | Race condition | Overlapping operations on shared data whose outcome depends on execution order |
| 30-1 | Lost update | A write based on a stale value overwriting an earlier update |
| 30-2 | Durable Objects | Cloudflare primitive providing globally unique named instances with dedicated storage |
| 30-2 | Durable Objects class | Type defining the behavior shared by Durable Objects of the same kind |
| 30-2 | Durable Objects namespace | Scope within which instance names resolve uniquely |
| 30-4 | Trait | Rust mechanism defining shared behavior interfaces implemented by types |
| 30-4 | `impl` | Keyword starting a method or trait implementation block for a type |
| 30-4 | `Self` | Keyword referring to the implementing type itself |
| 30-4 | `&self` | Receiver parameter borrowing the current instance immutably |

#### Instance selection and storage API

| First seen | Term | Summary |
|---|---|---|
| 30-2 | `.storage` | Method selecting the per-instance storage backend for a Durable Object class |
| 30-2 | `#[durable_object]` | Attribute macro registering a struct as a Durable Object class |
| 30-2 | `State` | Runtime handle providing access to a Durable Object’s dedicated storage |
| 30-3 | `Bindings::durable_object` | Method retrieving a Durable Objects namespace handle from a Binding |
| 30-3 | `get_by_name` | Method obtaining a stub for a named instance in a namespace |
| 30-3 | `status_code` | Method reading the HTTP status code of a response |
| 30-3 | `Response::text` | Method reading the response body as a `String` |
| 30-3 | `DurableObject::new` | Initialization function called by the runtime on creation or after eviction |
| 30-3 | `DurableObject::fetch` | Request handler function on a Durable Object instance |
| 30-4 | `storage()` | Method on `State` returning the instance’s storage handle |
| 30-4 | `storage.get` | Method reading a value by key from per-instance storage |
| 30-4 | `saturating_add` | Addition method that clamps at the type’s maximum instead of overflowing |
| 30-4 | `storage.put` | Method writing a key-value entry to per-instance storage |

#### Internal requests and responses

| First seen | Term | Summary |
|---|---|---|
| 30-1 | `Method` | `worker` type representing HTTP methods such as `GET` and `POST` |
| 30-1 | `Bindings` | Hermet type for accessing configured Bindings by name |
| 30-3 | `Request` | `worker` type representing an HTTP request |
| 30-3 | `Request::new` | Constructor creating a `Request` from a URL and HTTP method |
| 30-3 | `fetch_with_request` | Method sending a `Request` to a Durable Object stub |
| 30-4 | `req.method()` | Method returning the HTTP method of an incoming `Request` |
| 30-4 | `Response` | `worker` type representing an HTTP response |
| 30-4 | `Response::ok` | Constructor creating an HTTP 200 `Response` with the given body |

#### Configuration methods in `cloudflare.rs`

| First seen | Term | Summary |
|---|---|---|
| 30-2 | `.export_name` | Method specifying the Durable Object class name referenced by a Binding |
| 30-2 | `.exports` | Method registering classes exported by the Worker |

### On to the next chapter

In this chapter, Durable Objects aggregated concurrent updates without losing clicks, but other open browser windows still required a manual reload to see new counts. In Chapter 31, you will build a real-time reading group chat room on top of Durable Objects that pushes messages directly to open screens (Hermet handles connection tracking, so you won’t need to write a class like `Tally` by hand).

Next up — Chapter 31 — Communicating in real time
