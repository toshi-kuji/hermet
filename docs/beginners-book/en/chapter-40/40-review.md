## Chapter 40 review — A bookmark that still works tomorrow

It started with a request for one more pickup location. All we added to the table was a single column called `pickup`. On the morning Aki asked, it looked like a one-line edit in the editor, but the critical verification work sat immediately before and after applying that line.

Before applying it, we put Tanaka’s row in place and verified the new column could not be read yet; afterward, we confirmed Suzuki could still register using the existing flow. From there, we recorded changes in Git, automated checks in GitHub Actions, separated incident logs from billing metrics, and established a baseline procedure for upgrading Hermet. Every check in this chapter ran locally in `local` mode; nothing was deployed to production (`default`).

### Operations handoff checklist

The table below consolidates the handoff notes maintained since Section 40-2:

| What someone might ask tomorrow | Today’s notes |
|---|---|
| What changed? | We added a column to the members table that lets us leave the pickup location blank. |
| What happened to the existing member? | The number stayed the same. We could record `desk` just for Tanaka, the person we asked. |
| Does the old registration still work? | After adding the column we could register Suzuki with just an address and the time of joining. |
| What would it take to recreate this? | The store’s commit, the Hermet commit it used, the CLI version, and the selected mode. Prepare practice data separately. |
| Where do the checks run? | The GitHub Actions job specifies `HERMET_MODE=local cargo test --locked --lib`. Install the same version of `hermet` in any job that uses the CLI. |
| What if someone gets “Not found”? | Check when it happened and at which URL. Note both Japan time and UTC. Look at the physical bookmark and the status code, too. |
| What if the numbers go up? | Look separately at requests, processing time, and amounts read and written. A `HIT` still counts as a request. |
| What about upgrading? | Note which of the four steps you’ve reached. Compare against the results of the four local commands and three requests. |
| What’s left to do? | Build the pickup selector, set up the store’s configuration, and run checks where the site will actually be served. Decide how to honor preferences already accepted if we roll back. |

Keeping remaining work explicit in the final row prevents announcing unfinished features and lets the next operator see immediately where to resume.

### Check your understanding

1. The check passed in `local`. In `default` it stopped at a missing sender setting. How much have you verified about the destination for the members table?
2. The `SELECT` before we added the column failed. Afterward we got a row containing `null`. What’s the difference between those results?
3. You’ve retrieved five SQL files from Git history. Can you now read which pickup location Tanaka chose?
4. Both tests passed. Have you verified that the URL printed on a bookmark will get someone to the members’ page?
5. We split the work of checking and deploying into two jobs. Why does the second runner need some of the same things we prepared on the first?
6. We had 12 million billable requests in a month. If all we could do was halve CPU time, which costs in this chapter’s estimate would remain?
7. You chose `Cache::Ttl` with a one-day lifetime for a page describing a book. You redeploy at noon. What happens if the first request after that comes in the evening?
8. When you go back to yesterday’s program, should you always restore the members table to yesterday morning, too?

### Answers and explanations

#### 1. Verification scope between `local` and `default`

Only the `local` configuration was verified. Because `default` stopped on a missing required setting and skipped subsequent checks, you have not yet verified that the production D1 ID points to the intended members table.

#### 2. Missing column error vs. `null` value

The first query failed because no column with that name existed in the table. The second succeeded against the updated schema and returned an existing row whose value in that column is not yet set (`null`).

#### 3. Migration SQL vs. runtime data

No. The five SQL files define the table schema only; individual member preferences (such as Tanaka’s `desk`) live in the runtime database. That is why Section 40-4 recorded Tanaka’s test data separately in the handoff notes.

#### 4. Unit tests vs. live URL routing checks

No. The two unit tests verified email content and setup SQL, not HTTP routing. Testing the live URL directly is what catches issues such as a one-letter mismatch between `/accounts` and `/account`.

#### 5. Why the deploy runner needs matching inputs

Each GitHub Actions job starts on a fresh, isolated runner. The deploy job validates the build record against the site configuration and output files, so it requires the same site commit, the same `hermet` CLI version, the same `--mode`, and the same environment variables read by `require_env`; any mismatch aborts before deployment.

#### 6. Remaining request overage (US$0.60) after halving CPU time

Halving CPU time brings it to 18 million milliseconds—within the 30-million-millisecond allowance—so the CPU overage disappears. The 2-million-request overage (US$0.60) remains, leaving US$5.60 with the US$5 minimum (excluding other services). Higher cache `HIT` rates do not reduce this request charge.

#### 7. `Cache::Ttl` behavior after deployment

The Shared Renderer cache starts empty after every deployment. Even though the one-day TTL has not elapsed, the first request after deployment reassembles the page—unless the page explicitly uses `.keep_across_deploys(version)`.

#### 8. Worker rollback vs. D1 data restoration

Not necessarily. A rollback reverts only the Worker version and leaves D1 and KV contents intact. Because legitimate updates may have arrived since yesterday morning, first verify whether the older Worker can operate on current records; even if data restoration is needed, evaluate what subsequent updates would be lost before restoring.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 40-1 | Production environment | Where the site runs for actual customers |
| 40-1 | Development environment | Where you try out changes |
| 40-2 | `.mode()` | A method that adds another group of settings you can select by name |
| 40-2 | `require_env` | A method that reads a required environment variable and returns an error if it’s missing |
| 40-3 | `ALTER TABLE` | SQL for changing the structure of an existing table |
| 40-3 | `ADD COLUMN` | An instruction to add a column |
| 40-3 | `hermet d1 migrate` | A command that applies changes to remote D1 one file at a time, recording each change with it |
| 40-4 | `git commit` | A command that records selected changes in the history with a message |
| 40-4 | Branch | A line of development in Git |
| 40-5 | GitHub Actions | A GitHub feature that can carry out a series of jobs you specify |
| 40-5 | Workflow | A description of when to run work and in what order |
| 40-5 | YAML | A file format that pairs names and values and uses indentation to show nesting |
| 40-5 | Job | A unit of work that runs independently within a workflow |
| 40-5 | Runner | A computer provided to run a job |
| 40-6 | Log | A record of activity kept for later reading |
| 40-6 | Workers Logs | A way to collect and inspect Worker activity for up to seven days |
| 40-6 | `Worker::observability` | A way to pass logging settings to the deployed Worker |
| 40-6 | Sampling | Selecting a fraction of events to record |
| 40-7 | `rows_read` | Here, the number of rows read by a D1 operation |
| 40-7 | `Cache::Ttl` | Use a cached copy for a set time. Normally starts empty after deployment. |
| 40-7 | `Limit::exact` | Use D1 to enforce an exact limit over a period |
| 40-8 | `hermet update` | A command that brings dependencies into line with what the current CLI writes |
| 40-8 | Git tag | A name for a point in history that can later be moved |
| 40-8 | Rollback | Returning to a previous version |

### Volume 3 wrap-up

Volume 3 worked through the three stages introduced in Section 29-1 for turning a site into an operated service:

- **Chapters 29–33 (Advanced Cloudflare features)**: Asynchronous queues, concurrency-safe counters, real-time messaging, signature-verified webhooks, and offline-capable reading, designed to withstand duplicate deliveries and dropped connections.
- **Chapters 34–36 (Capstone projects)**: An online bookstore, a community contribution site, and an online dictionary combining the Chapter 1 design questions, author/reviewer separation, and rendering-vs.-latency trade-offs.
- **Chapters 37–40 (Post-launch quality, security, and operations)**: Automated tests, access control and secret management, custom domains, and operational procedures for updating schemas and code without breaking public URLs.

The four ongoing concerns of service operations were each practiced as far as local verification allows:

- **Load**: Concurrent counters and per-service cost breakdowns (requests, CPU time, D1, KV)
- **Failures**: Retry design and isolating status codes or single-character URL typos in logs
- **Changes**: Backward-compatible schema migrations and the four-step Hermet upgrade flow
- **Operations**: Handoff notes and automated GitHub Actions checks

#### Before you decide to go live

Every exercise in this volume ran locally with `--mode local` and fictional members; nothing was deployed to Cloudflare. As flagged in Chapter 28 and the start of Chapter 29, review these boundaries before launching a site that handles real customer data:

- **The state of Hermet**: The README says that Hermet is under active development and that its API will change. According to `SECURITY.md`, it has not undergone an independent security audit, and its assurances go no further than the protections documented in the README and checked by Hermet’s own test suite. Review it yourself before production use.
- **Out-of-scope responsibilities**: Application-level authorization—such as scoping queries with `WHERE member_id = ?1` in Chapter 28—is the site’s own responsibility and is not verified by Hermet’s checks. `SECURITY.md` explicitly excludes site-specific code as well as the looser local substitutes used by `hermet dev`.
- **Maintenance policy and current docs**: Fixes apply only to the latest tagged release and will not reach the commit pinned in this book. Cloudflare pricing and Workers Logs behavior reflect the dates checked in the text; re-read current official documentation before going live.

What you have verified so far is that data stays isolated and planned change sequences work locally with fictional members. Keep that scope in mind when deciding whether to accept real customer information.

### The core design framework across all 40 chapters (three questions)

Chapter 1 opened by showing that a local `index.html` path cannot be shared with another person:

```text
file:///Users/you/my-page/index.html
```

A public URL, by contrast, lets any visitor open the same book page:

```text
https://hidamari.example/books/1
```

On that page, the title, cover, and price are identical for everyone, the greeting, cart count, and login link vary per user, and the quantity `+` button operates entirely in the browser. Chapter 1 captured these boundaries in three questions:

- **Sharing** (same for everyone?) → Shared HTML (`.prerender()`, `Cache::Ttl`, etc.)
- **Personalization** (varies per visitor?) → Server Island
- **In the browser** (handled locally without the server?) → Client Island

The `/account` bookmark in Chapter 40 follows the exact same architecture: the printed URL and `/login` screen are shared, while the pickup preference after login is per-member. Across all 40 chapters, those three design questions have stayed constant while the tooling and operational discipline to verify and maintain them have grown. Start every new site by classifying its UI elements against these three questions.

### On to the appendices

That concludes the main text. The twelve appendices that follow serve as a reference you can consult in any order. Key pointers for Chapter 40 include:

- Appendix E: HTTP status codes such as `404` and `302` (Section 40-6)
- Appendix G: CLI commands and options (Section 40-8 and others)
- Appendix H: Per-mode configuration settings (Sections 40-2 and 40-8)
- Appendix L: Working with `AGENTS.md` and `hermet agents` (Section 40-8)

Each appendix lists the section numbers where its items first appeared so you can jump back to the relevant explanation whenever needed.

Next up — A guide to the appendices
