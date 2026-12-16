## Appendix H — Settings in cloudflare.rs

“I want to load a cover, but I can’t remember which file I wrote the name in.” Open `cloudflare.rs` in the project where you built the page with the covers and look for `COVERS`. Once you’ve found the name, use this appendix to see what to compare it with next.

This book pins Hermet to `b3ac635`. Use the method names and short expressions in the tables as landmarks when you’re looking for the corresponding settings.

### Choose a file

| What you want to change | Where to start | What to look for |
|---|---|---|
| The Worker’s name or what it connects to | `cloudflare.rs` | `Worker::new`, `.env` |
| Use the names from your settings in the bookstore program | `src/lib.rs` | `hermet::bindings!` |
| Have the Worker receive scheduled events or queue deliveries | `src/lib.rs` | `#[event(scheduled)]`, `#[event(queue)]` |
| Which pages or functions to call | `src/manifest.rs` | `.page`, `.form`, `.cron`, `.consumer` |
| What we may read to produce the same response for everyone | `src/manifest.rs` | `.shared_d1`, `.shared_kv`, `.shared_r2` |
| Which tables to set up in D1 | A folder such as `db/migrations/DB` | SQL files under the binding name |
| Where a page may load images or audio from | `Cargo.toml` | `images` and `media` under `[package.metadata.hermet]` |

Even for a single name like `DB`, the choice of database goes in one place and the choice of table and rows goes in another. Check both the manifest that sets the limits on what you may read and the SQL that picks the rows. Seeing `.shared_d1` alone, for instance, is hardly enough to conclude you may send members’ records to everyone.

### Trace the settings from the cover storage

Here are the settings for `gallery` from Chapter 22, with the explanatory comments left out. We made up `local-gallery` and `gallery-covers-local` for the local example. We didn’t obtain these values from Cloudflare.

```rust
use hermet_config::*;

pub const DB: D1 = D1::binding("DB");
pub const COVERS: R2 = R2::binding("COVERS");

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().build(Build::prerender()).worker(
        Worker::new("gallery")
            .compatibility_date("2026-11-13")
            .env(DB, bindings::d1().id("local-gallery").name("gallery-books"))
            .env(COVERS, bindings::r2().name("gallery-covers-local")),
    ))
}
```

Pair each of the two constants at the top with its `.env` at the bottom.

```text
Constant           Type      What we chose in .env

DB                 D1        id is local-gallery, name is gallery-books
COVERS             R2        name is gallery-covers-local
```

Figure H-1  Match the type after the name to the kind of resource it connects to

In `pub const DB: D1 = D1::binding("DB");`, the `DB` on the left is a Rust constant. The `"DB"` in parentheses is the name the Worker sees. Use the name inside the quotes for `hermet dev d1 DB` and for the migration folder `db/migrations/DB`. Save `gallery-books` for the database name.

### Start at the first function

| Text to find | What to read | At the bookstore |
|---|---|---|
| `site()` | Which modes are available and which function builds each configuration | `Site::new(default)` |
| `.mode` | Add a named mode | `.mode("local", local)` |
| `ctx.require_env` | Read an environment variable needed to build this configuration | `ctx.require_env("LOGIN_DB_ID")?` |
| After `Config::new` | Build settings, Worker, and publication details for that mode | `.build`, `.worker`, `.public_origin` |
| Inside the parentheses of `Worker::new` | Worker name | `Worker::new("gallery")` |
| After `Worker::new(…)` | Compatibility date, features to use, and what triggers the Worker | `.compatibility_date`, `.env`, `.triggers` |

**`Ctx`** is the type a configuration function receives so it can read the selected mode and local environment variables. In the example above, `_: &Ctx` means we accept it and never look inside. When we read different settings for different modes, as in Chapter 40, you’ll see us give it the name `ctx` and use it.

When you see `Result<Config, ConfigError>`, success gives you the configuration for that mode and failure gives you a reason. If a required variable is missing and you stop at `?`, changing the Worker name farther down won’t help. Start by checking whether you’re looking at the mode you intended.

### Choose a check for your mode

For the differences between `--mode`, `--deploy`, and `--full` with `hermet check`, see the table in “Choose between checking and building” in Appendix G. Here we’ll look at what a check can tell you when you’re the one writing `cloudflare.rs`.

| What you can learn from a check | What’s still unknown |
|---|---|
| Whether the function for the selected mode could build the configuration without returning an error | Whether you have permission to deploy to the real account with those settings |
| Whether the binding type matches the kind of resource you connected with `.env` | Whether the database or bucket identified by `.id` or `.name` actually exists on Cloudflare |
| With `--deploy`, whether the required deployment settings are in place | Whether the site will work as expected in a browser after deployment |

None of these checks deploys anything. They also leave the actual destination names and cloud billing settings alone.

The word `local` by itself can’t keep an operation on your computer. The `--mode` option chooses the configuration. The command that runs a local server is `hermet dev`. Even in `gallery`, where all we wrote was `Site::new(default)`, you can try `hermet dev` without specifying a mode.

Each mode uses what its own configuration function returns. Selecting `local` doesn’t automatically inherit the settings from `default`. To run the same bookstore code in both modes, you might give D1 and KV the same binding names and types in each, changing the resources they point to. Keep the names of queue consumers consistent across modes as well.

### Look up a binding

Names such as `DB` and `JOBS` in the table were choices we made in each project. If you chose other names in your files, follow the type and the spelling after `bindings` to find the right line.

| Purpose | Example name and type | What to connect in `.env` | What to check |
|---|---|---|---|
| D1 | `DB: D1` | `bindings::d1()` | Both `.id` and `.name`. Check the migration folder name too (18-5). |
| Workers KV | `NOTICES: Kv` | `bindings::kv()` | The `.id` identifies the namespace. You specify keys inside it separately (21-2). |
| R2 | `COVERS: R2` | `bindings::r2()` | The `.name` is the bucket name. Use `.shared_r2` to restrict key prefixes (22-5). |
| Send email | `MAIL: Email` | `bindings::send_email()` | The destination goes in `.destination_address`, the list of permitted senders in `.allowed_sender_addresses` (17-3). |
| Limit requests | `BRAKE: RateLimit` | `bindings::rate_limit()` | Check `.namespace` and `.simple`. The order in `.simple(2, 60)` is two requests, then 60 seconds (17-7). |
| Send to a queue | `JOBS: Queue` | `bindings::queue()` | Put the actual queue name in `.name` (29-2). |
| Durable Objects | `COUNTER: DurableObject` | `bindings::durable_object()` | Compare the class name in `.export_name` with `.exports` (30-2). |
| Pass configured text | `"LOGIN_FROM"` | `bindings::text(from)` | The sender in this example. Keep secret values out of the configuration text (Chapters 25 and 40). |
| Pass several values together | `"LIMITS"` | **`bindings::json`** | Passes a JSON setting combining values such as strings and numbers to the Worker. One example pairs a limit’s name with a number. |
| Read public files from a Worker | `"ASSETS"` | `bindings::assets()` | The binding that lets the Worker work with files. See the `Worker` settings below for what happens if a file is missing. |

Some name mix-ups are easier to catch early than others. If `COVERS` has the type `R2` and you accidentally give it a KV configuration, the types don’t go together and the local check stops. Give it the name of another bucket, though, and Hermet has no way to tell from the spelling alone which store’s covers you wanted.

In this version, `hermet deploy` won’t automatically create D1 databases, KV namespaces, R2 buckets, or queues for you. Opening something in a local exercise tells you nothing about whether its real destination exists. Durable Object classes have a separate mechanism that uses their declarations during deployment.

### Look up what starts the work

| When it runs | In `cloudflare.rs` | What to check on the bookstore side |
|---|---|---|
| At a scheduled time | `triggers::scheduled` in `.triggers` | `#[event(scheduled)]` and `.cron`. Times are in UTC. Cloudflare’s documentation numbers Sunday 1 and Saturday 7, so a three-letter name such as `MON` helps avoid mix-ups (23-3). |
| On delivery from a queue | `.name` on `triggers::queue(RUN)` | `#[event(queue)]` and `.consumer`. Keep the sending end `JOBS` separate from the consumer `RUN` (Chapter 29). |
| After delivery retries still haven’t finished the job | `.max_retries`, `.dead_letter_queue` | The settings to receive items from the destination queue and the job of the person reviewing them (29-5). |
| When calling the same counter by name | `exports::durable_object` in `.exports`, plus `.storage("sqlite")` | Distinguish the class name under `#[durable_object]` from the individual object you select with `get_by_name` (Chapter 30). |
| During a WebSocket conversation | `.websockets(WebSockets::Enabled)` | `hermet::websocket_classes!` and the `.websocket` entry point (Chapter 31). |

v0.12.0 adds two optional settings to `triggers::queue`. Use `.retry_delay(seconds)` for the delay between retries and `.max_concurrency(batches)` for the number of batches Cloudflare may process at once. The local simulator redelivers retries immediately and processes one batch at a time.

If the bookstore sends to a queue and receives from that same queue, check that the two `.name` settings in `.env` and `.triggers` agree. That’s where the print desk’s `bookshop-prints` appeared twice. We only received from `bookshop-review`, so we didn’t add a binding to send to it.

### When a Durable Object changes names

An **`Export`** in the list passed to `.exports` describes how the Worker handles one Durable Object class. Look after `exports::durable_object` to see whether you’re declaring a class in use now or specifying what happens to an old name. Use this list for a review before deployment. We won’t try deleting anything as an exercise.

| What to do with the class | What follows the declaration | What else to check |
|---|---|---|
| Keep using the current name | `.storage("sqlite")` | Check the actual class name exported by the Worker. Use that same name in the binding’s `.export_name`. |
| Change a previous name | On the old name, specify the new name with `.renamed_to`. | Declare the new name with its storage in the same list. Update the code and binding to use the new name. Deployment carries the objects and their data over to the new name. |
| Retire the class and delete its data | `.deleted()` on the old name | Check for remaining exports in the code or references from bindings. The next deployment deletes the objects and data for that class. You can’t undo this. |

Choose just one of these for each name. For a rename, put the destination on the old name and the storage on the new one. Running `hermet dev` won’t rename or delete classes on Cloudflare. Data remaining on your computer is no assurance that it’ll still be there after deployment.

### Choose how to build

If you start with `Config::new()` and leave out `.build`, the default is `Build::worker_build().release()`. The example in Chapter 22 specified `Build::prerender()` explicitly. Both build a Worker. They differ in when they turn pages into HTML and which extra settings you can supply.

| What to pass to `.build` | When to use it | How to read it |
|---|---|---|
| **`Build::worker_build()`** | A build method that lets you choose optimizations and features individually when building a Worker | Add `.release()` for optimization and select Cargo features by name with `.features`. Passing just `Build::worker_build()` explicitly leaves off `.release()`. |
| `Build::prerender()` | You have pages to turn into HTML at build time. | Generates and checks the selected pages in addition to building the Worker. Leave `.release()` and `.features` off this option. |

Suppose you want to avoid running the Worker every time someone opens the business hours page. Look at both the build configuration and `src/manifest.rs`. Use `Build::prerender()` to make page generation possible, then choose the pages to generate with settings such as `.prerender()`. The build setting in `cloudflare.rs` alone won’t select the business hours page.

### Settings for public files and the Worker

| Where | Setting | What it determines |
|---|---|---|
| `Config` | `.service_worker` | Which generated pages to handle offline. See 36-5 for `ServiceWorker::scope("/")`. |
| `Config` | **`ServiceWorker::removed()`** in `.service_worker` | Tells the browser to remove the previous service worker’s registration and dedicated cache. |
| `Config` | `.public_origin` | The basis for public URLs. Leave off the trailing slash, as in `https://hidamari.example`. This won’t redirect visitors or acquire a domain. |
| `Config` | `.web_analytics` | Allows the analytics script to load. Starting measurement on Cloudflare takes a separate setting (39-8). |
| `Worker` | `.compatibility_date` | How far forward in time the Worker accepts compatibility changes. This date is independent of publication and manuscript revision dates. |
| `Worker` | **`Worker::compatibility_flags`** | A method for specifying individual compatibility settings by name alongside the date. Pass a list of names. |
| `Worker` | `Worker::observability` | Accepts settings for features such as Workers Logs in JSON. Start here to review what and how much to log (40-6). |
| `Worker` | **`Worker::assets`** | A method for configuring how to handle static asset URLs and missing files. |
| `Worker` | `.domains` | The full list of custom domains to associate with this Worker. Include existing ones you intend to keep. |

One setting is missing from the table. Even if you write nothing about Workers Caching in `cloudflare.rs`, this version of Hermet adds settings to enable it during the build. It’s enabled for the Worker overall and for the Renderer entry point that builds shared HTML, and disabled for the Gate entry point that first receives the request (4-2, Appendix K). You won’t find it here because the site doesn’t control that setting. For the implications for billing, the sidebar in Section 4-2 covers what we could confirm from the official documentation.

#### An old notice lingers in the browser

Suppose a site that used `ServiceWorker::scope("/")` is retiring its offline features. Simply deleting that line from the settings leaves the old registration in the browsers of people who’ve already visited. When you specify `ServiceWorker::removed()`, Hermet prepares a program at `/sw.js` to clean up the old registration and the caches Hermet created. Editing a setting on your computer won’t make them disappear from everyone’s browsers at once.

#### Change how URL endings and missing pages work

You can pass `Worker::assets` a configuration that starts with `Assets::new()`. The `.html_handling` setting controls details such as trailing slashes in URLs when serving HTML. The `.not_found_handling` setting controls what happens when there’s no matching file. Here are the values the pinned version accepts, in case you want to check your spelling.

| Setting | Available strings |
|---|---|
| `.html_handling` | `auto-trailing-slash`, `force-trailing-slash`, `drop-trailing-slash`, `none` |
| `.not_found_handling` | `none`, `404-page`, `single-page-application` |

These settings govern public files. Suppose a Rust function takes a book number and returns a `404` because there’s no matching book in the table. Start your investigation in that function. Two errors that both say “Not Found” can have very different causes, and changing the static asset settings won’t put a missing book in the table.

### Rules for accounts and URLs

- **`Config::account_id`** lets you put the deployment account ID in the configuration. In this version of Hermet, it takes precedence over the environment variable `CLOUDFLARE_ACCOUNT_ID` when present. The API token serves a separate purpose.
- `Worker::workers_dev` controls whether people can open this Worker at a `workers.dev` address. If omitted, it defaults to off if there’s at least one name in `.domains` and on if there are none. Wrangler follows the same rule.
- `Worker::preview_urls` controls whether to allow **version URLs**, which open a specific version of a Worker directly. You may see the older name, `preview URLs`. If omitted, the setting takes the same value as `workers_dev` above.

On a site like Hidamari Books with no custom domain and both settings omitted, Hermet sends both `workers.dev` and version URLs as enabled. According to Cloudflare’s documentation, anyone can open a version URL if it’s enabled (4-6). If an older version contains something you shouldn’t have published, someone may still be able to read it at that version’s URL even after you send a corrected version.

In this version of Hermet, writing `.workers_dev(false)` and omitting `.preview_urls` means version URLs are also sent as disabled. We read that rule in the source code. We didn’t verify it by sending the settings to Cloudflare. Cloudflare’s documentation also says that disabling `workers.dev` in the dashboard alone won’t disable version URLs. If you want both off, writing `.preview_urls(false)` as well makes that clear to the next person reading the settings.

When you pass a nonempty list to `.domains`, that list becomes the reference point for deployment. Leaving out a previously associated name may detach it. If you omit the setting entirely or pass an empty list, this version of Hermet leaves associated names alone. A successful local check can’t tell you who controls an actual name or where it’s currently assigned.

### Look up a message from a check

| Part of the message | Where to look first |
|---|---|
| `config.missing` | Are you in the site’s folder? Use `pwd` and `ls` to find `cloudflare.rs`. |
| `config.wrangler_file` | Look for `wrangler.toml`, `wrangler.json`, or `wrangler.jsonc` in the same place. This version of Hermet reads site settings from `cloudflare.rs`. Check what another tool’s configuration contains before removing anything. |
| `config.mode_unknown` | Is the name you chose among the modes set up with `Site::new` and `.mode`? |
| `config.unevaluated` | Find the first cause above this message. Check for Rust type mismatches, dependency locations, and required environment variables. |
| `config.checks_skipped` | Some checks were skipped because the configuration couldn’t be read. Fix the cause and repeat the check under the same conditions. |

### What we verified

We compared the settings against `crates/hermet-config/src/lib.rs` and `README.md` at the pinned revision and against the local practice sites. All 37 tests included with the configuration library passed. We didn’t deploy, change domains or classes, or send email.

For the Cloudflare side, we checked the official documentation on [Bindings](https://developers.cloudflare.com/workers/runtime-apis/bindings/) and [Compatibility dates](https://developers.cloudflare.com/workers/configuration/compatibility-dates/) on December 13, 2026.
