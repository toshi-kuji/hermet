## Chapter 32 review — Another call about number 71

Hidamari Books received three webhook notifications from the warehouse about *Rust for Beginners*, yet Aki accurately told the customer it arrived twice yesterday. This review consolidates the webhook signature verification, deduplication, and display decoupling built in this chapter.

### Deduplication summary by notification ID and book number

| Arrival order | Notification ID | Book number | DB row added |
|---|---:|---:|---|
| Midday shipment (initial) | 71 | 1 | Notification 71 |
| Midday shipment (retry) | 71 | 1 | None (`DO NOTHING`) |
| Evening shipment | 72 | 1 | Notification 72 |
| Next morning’s shipment | 73 | 2 | Notification 73 |

For every notification that passed Gate’s HMAC-SHA256 verification and `receive`’s payload checks, uniqueness was enforced by the primary key `id`. Although the first three requests shared the same book number and all returned `200 OK`, only two rows were inserted—one per distinct notification ID.

Because this table stores only arrival events and tracks neither shipment quantities nor sales, it cannot answer whether a copy is still in stock. Accordingly, the board heading is “Arrival notices” rather than “Inventory.”

### Check your understanding

1. Suppose nobody opened the bookstore’s notice board until the store opened in the morning. Who receives an arrival notification from the warehouse?
2. We changed one character in the body of notification 71 to make it notification 72. Both numbers are fine for the store to accept, so why did we get `400`?
3. Once we know the signature matches, can we go ahead and put any book number up on the board?
4. If even the next shipment of the same book gets treated as a repeat of the same notification, which number would you want to take another look at?
5. Why did we answer the same notification with `200` both times? How many lines will appear on the board afterward?
6. Even with `Cache::None`, the browser still showed the same two lines when a new shipment came in. What exchange hadn’t happened yet?
7. Suppose someone copied a message on its way from the warehouse to the store. The next week that person sends the same body and the same signature to the store. What happens in the signature check? Does the board get a new line?
8. The warehouse terminal gets `500 Internal Server Error` and the store terminal says `the signing secret (ARRIVAL_KEY) is not configured`. Where do you check?

### Answers and explanations

#### 1 Receiving webhooks without an open browser

The bookstore server program receives `POST /arrival`. Locally, the running `hermet dev` server handles it (when stopped, the endpoint is unreachable); in production, a Cloudflare Worker runs on demand when a request arrives.

#### 2 Mismatch between raw body and signature

Only the body changed to `72` while notification 71’s signature remained attached. Gate’s HMAC-SHA256 check failed with `Mismatch` and returned `400 Bad Request` without calling `receive`.

#### 3 Business validation after signature verification

No. Signature verification only proves sender authenticity. `receive` must still validate `id >= 1` and allowed book numbers (`1` or `2`) before recording the mapped title.

#### 4 Primary key selection

Check whether the book number was mistakenly used as `PRIMARY KEY`. Because book numbers repeat across shipments, the per-event notification ID must be the primary key.

#### 5 Idempotent `200 OK` responses and board rows

In both attempts, the arrival is safely recorded in D1, so returning `200 OK` lets the warehouse stop retrying. `ON CONFLICT(id) DO NOTHING` prevents duplicate rows, leaving only one line for notification 71 on the board.

#### 6 Missing browser reload (`GET /board`)

The browser had not requested `GET /board` since the shipment arrived. `Cache::None` rebuilds the page from D1 on the next request; it does not push updates to open tabs.

#### 7 Replay attacks and database deduplication

Signature verification succeeds because `Verify::hmac_sha256` does not check timestamps, so a copied request can be replayed. However, no new row is added because the notification ID already exists in `arrivals` and `ON CONFLICT(id) DO NOTHING` ignores it—deleting old rows removes this protection.

#### 8 Diagnosing a missing shared key (`500`)

The Gate fails closed with `500` when the key cannot be loaded. Because `(ARRIVAL_KEY)` appears in the log, the argument order in `Verify::hmac_sha256` is correct (reversing them would log `X-Arrival-Signature`). Verify that `.dev.vars` sits next to `Cargo.toml` with `ARRIVAL_KEY=...`, restart `hermet dev`, and confirm `.dev.vars: ARRIVAL_KEY` appears under `Ready:`.

### Key terms

#### Webhook and signature basics

| First seen | Term | Memory aid |
|---|---|---|
| 32-1 | Webhook | Mechanism where an external service posts an HTTP request to an agreed URL when an event occurs |
| 32-1 | Notification ID | Unique identifier assigned by the sender to distinguish one event from others |
| 32-1 | curl | CLI tool for sending and inspecting HTTP requests from the terminal |
| 32-1 | Shared key | Secret value shared in advance only between sender and receiver |
| 32-1 | Signature | Verification value computed from the request body and shared key and sent with the request |
| 32-1 | HMAC-SHA256 | Message authentication code algorithm computing a signature from a shared key and message |

#### Hermet webhook APIs

| First seen | Term | Memory aid |
|---|---|---|
| 32-2 | WebhookBody | Type delivering the signature-verified request body to the handler |
| 32-2 | context::Webhook | Type of the context received by a webhook handler (`ctx.bindings()` gives access to D1 and others) |
| 32-2 | body.json() | Deserializes the webhook body from JSON into a target Rust type |
| 32-2 | &#124; | Rust `match` OR pattern matching either side with the same arm |
| 32-2 | .dev.vars | Local file (gitignored) storing named environment variables and secrets for `hermet dev` |
| 32-2 | .webhook() | Registers a webhook endpoint on the Hermet `App` |
| 32-2 | Webhook::at | Pairs a path, verification method, and handler into a webhook route |
| 32-2 | Verify::hmac_sha256 | Configures HMAC-SHA256 verification using a header name and secret variable name |

#### `curl` testing and error inspection

| First seen | Term | Memory aid |
|---|---|---|
| 32-3 | Hexadecimal notation | Base-16 notation using `0`–`9` and `a`–`f` (64 chars for SHA-256) |
| 32-3 | &#92; | Trailing shell line-continuation character |
| 32-3 | -i | `curl` flag that prints the response status line and headers |
| 32-3 | -H | `curl` flag that adds a request header |
| 32-3 | --json | `curl` flag (7.82.0+) sending a JSON POST body with `Content-Type: application/json` |
| 32-3 | application/json | Media type identifying JSON payloads |
| 32-3 | --data-binary | `curl` flag sending raw body bytes verbatim in a POST request |
| 32-3 | Content-Length | HTTP header specifying the byte length of the message body |
| 32-3 | Replay attack | Resending a captured valid signed request to trigger duplicate processing |

#### Optional signature calculation with OpenSSL

| First seen | Term | Memory aid |
|---|---|---|
| 32-4 | printf | Command outputting formatted text (used without a trailing newline) |
| 32-4 | &#124; in the terminal | Shell pipe passing stdout from the left command to stdin of the right command |
| 32-4 | OpenSSL | CLI tool for cryptographic and HMAC calculations |
| 32-4 | dgst | OpenSSL subcommand computing digests from input data |
| 32-4 | -sha256 | OpenSSL flag selecting SHA-256 as the hash algorithm |
| 32-4 | -hmac | OpenSSL flag computing an HMAC with the specified key |

### On to the next chapter

This chapter’s arrival board assumed an online connection to fetch the latest D1 rows on every request. In the next chapter, you will add offline support so essential pages such as store manuals remain accessible even when the network is unavailable.

Next up — Chapter 33 — Building a site that works offline
