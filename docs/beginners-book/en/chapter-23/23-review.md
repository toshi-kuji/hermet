## Chapter 23 review — Handing over a morning job

Hidamari Books’ website now displays Report 33 (8 books) alongside the pickup notice “Pick up at the register.” Visitors see only the latest confirmed result, insulated from out-of-order deliveries and intermediate parse failures behind the scenes.

### Files created in this chapter

Below is the file layout in `bookshop/dashboard` along the data flow. `delivery.json` is the sample Report 31 file, while the scheduled job itself reads from KV (`FEED`).

| File | Responsibility |
|---|---|
| `cloudflare.rs` | UTC cron schedule for 9:00 a.m. JST and D1/KV binding definitions |
| `src/lib.rs` | Receiving Cron Triggers via `#[event(scheduled)]` and forwarding to `hermet::scheduled` |
| `src/manifest.rs` | Registering the `.cron` handler, shared bindings (`DB`, `NOTICES`), and `/arrivals` cache policy |
| `src/job.rs` | JSON deserialization and validation, idempotent D1 writes, and detailed error logging with `map_err` |
| `db/migrations/DB/0001_arrivals.sql` | `arrivals` table schema (primary key `issue` and `DEFAULT CURRENT_TIMESTAMP`) |
| `src/pages/arrivals.rs` | Latest report query (`ORDER BY issue DESC LIMIT 1`), JST conversion, and notice lookup |
| `src/pages/arrivals.html` | HTML template for expected arrivals and pickup instructions |

Locally we verified normal runs, duplicate handling, and error cases via manual `hermet dev cron` invocations (cloud-side automatic firing and the up-to-15-minute propagation window on schedule changes remain operational considerations).

### Summary of data stores and update mechanisms in Part 5

The table below summarizes how Hidamari Books uses Cloudflare data stores across Chapters 18–23.

| Store | Data stored | Chapter |
|---|---|---|
| D1 | Book details | Chapter 18 |
| D1 | Bookstore task list | Chapter 19 |
| D1 | Bulletin board notices | Chapter 20 |
| KV | Weekly news banner | Chapter 21 |
| R2 and D1 | Cover images and book-to-image mappings | Chapter 22 |
| D1 and KV | Arrival records and pickup instructions | Chapter 23 |

We also implemented two update mechanisms: **cache purging** after data changes (Chapter 20) and **scheduled jobs** that ingest external data at set times (Chapter 23).

All data in Part 5 is shared data—every visitor sees the same content, which allows rendered page caches to be shared across users.

### Check your understanding

1. The new releases coordinator writes Report 34 to KV one minute after the scheduled job runs. Reloading the page repeatedly still displays Report 33. Where should you look to diagnose the cause?
2. Between `{"issue":34,"copies":"0"}` and `{"issue":34,"copies":0}`, which payload can be recorded in D1?
3. Why is seeing `Done` from `hermet dev cron` not sufficient proof that a new report was inserted? Consider both error and non-error cases.
4. After recording Report 34, an unseen Report 29 arrives and is inserted with a newer `received` timestamp, yet the page still displays Report 34. Which SQL clause governs this behavior?
5. If the sender changes policy to send corrections under the same report number, will those corrections be reflected in D1 under the current implementation?
6. What happens if you change `/arrivals` to `.until_deploy()`?

### Answers and explanations

1. Compare `delivery` in `FEED` with the report numbers in D1 (`arrivals`). If D1 stops at Report 33, the page is correctly showing the highest recorded number; page visits do not trigger the scheduled job.
2. The second payload (`{"issue":34,"copies":0}`). Because `copies` is `u32`, the string `"0"` fails deserialization; with our current `read`, the first payload logs `invalid type: string "0", expected u32` in the server terminal.
3. Either the job returned an error logged to the server terminal, or the job succeeded without error but skipped the insert via `ON CONFLICT(issue) DO NOTHING` because that `issue` already existed. Check both server logs and D1.
4. `ORDER BY issue DESC LIMIT 1` in `src/pages/arrivals.rs`. Sorting by `received` would risk displaying a late-arriving old report as the latest.
5. No. `ON CONFLICT(issue) DO NOTHING` ignores rows with an existing `issue` and preserves the original row. If corrections reuse report numbers, the schema and update SQL must be redesigned.
6. `hermet check --full` fails to compile with `no method named until_deploy`, and the server will not start. Dynamic pages taking `context::Page` cannot use `.until_deploy()`; to cache them, use `Cache::Ttl` with an acceptable staleness window.

### Key terms

| First seen | Term | Summary |
|---|---|---|
| 23-1 | Dashboard | Single screen gathering key data to check current status at a glance |
| 23-1 | Scheduled job | Background task executed repeatedly at set times or intervals |
| 23-2 | `serde_json` | Crate for JSON serialization and deserialization with Serde |
| 23-2 | `serde_json::from_str` | Function that deserializes a JSON string into a specified type |
| 23-2 | `worker::Error::RustError` | Worker error variant carrying a custom message string |
| 23-3 | Cron Triggers | Cloudflare mechanism that invokes a Worker on a schedule |
| 23-3 | Cron expression | Five-field syntax specifying execution times and dates |
| 23-3 | Asterisk | Wildcard (`*`) in a cron expression matching any value in that field |
| 23-3 | `triggers::scheduled` | Function constructing a scheduled trigger setting from a cron expression |
| 23-3 | `.triggers` | Method registering trigger settings on a Worker |
| 23-3 | `CURRENT_TIMESTAMP` | SQL default inserting the current UTC date and time on row creation |
| 23-3 | Selecting all columns | Using `SELECT *` to retrieve every column of a table |
| 23-3 | `hermet dev cron` | Command sending a one-time Cron Trigger manually to a running local server |
| 23-4 | `context::Cron` | Type of the context received by a scheduled job, for accessing D1, KV, and more |
| 23-4 | `.kv` | Method retrieving a named KV handle from `bindings()` |
| 23-4 | `get` | KV method targeting a key for reading |
| 23-4 | `text` | KV method reading a key’s value as a string |
| 23-4 | Unit type | Rust type `()` representing the absence of a return value |
| 23-4 | `shared_d1` | `context::Cron` method retrieving a registered shared D1 binding with write access |
| 23-4 | `ON CONFLICT(issue) DO NOTHING` | SQL clause skipping an insert when primary key `issue` already exists |
| 23-4 | `.cron` | Method registering a scheduled job handler on the app |
| 23-5 | `#[event(scheduled)]` | Attribute marking the entry point function for Cron Triggers |
| 23-5 | `ScheduledEvent` | Type holding metadata about a scheduled trigger invocation |
| 23-5 | `Env` | Type providing Worker bindings at runtime |
| 23-5 | `ScheduleContext` | Execution context type for scheduled runs |
| 23-5 | `hermet::scheduled` | Hermet function dispatching a Cron Trigger to the app’s registered handler |
| 23-5 | `hermet::cached_app!` | Macro reusing the built app registry within the same Worker instance |
| 23-5 | `if let` | Rust control flow executing a block only when a value matches a pattern |
| 23-5 | `console_error!` | Macro writing an error message to server logs |
| 23-6 | `datetime` | SQLite function shifting a date/time string by a given offset |
| 23-6 | `AS` | SQL clause aliasing a computed column |
| 23-6 | `DESC` | SQL modifier sorting values in descending order |
| 23-6 | `LIMIT 1` | SQL clause restricting query output to at most one row |
| 23-6 | `shared_kv` (`context::Cron`) | Method retrieving a registered shared KV binding with write access |
| 23-7 | `map_err` | Method transforming an error value only when a `Result` is `Err` |

### On to the next chapter

Everything built so far is shared identically across all visitors. Displaying personalized content such as “Hello, Tanaka” requires linking multiple requests from the same visitor. In the next chapter, we examine how cookies and sessions work.

Next up — Chapter 24 — How sessions work
