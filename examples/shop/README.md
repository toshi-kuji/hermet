# Sample shop (the first Hermet sample)

A sample shop with a product list, product pages, a cart, members-only pages, offers by member type, and login. It exercises most of Hermet's features: shared HTML rendered on request and cached, Server Islands, Client Islands, forms and APIs, members-only pages, purge, middleware, and more. For prerequisites (Rust and the `hermet` command; `hermet` installs the worker-build it needs), see "Getting started" in the repository README. Running the shop needs neither Node.js nor Wrangler; the tests under `tests/` are Node.js scripts.

## Request limits

The login form limits each connecting IP to about 30 attempts per minute, also when the visitor is signed in:
a login can give a new user ID, and a count by user ID would start again with each one.
This slows repeated session creation while leaving room for retries. `src/lib.rs` counts before the Gate
and returns 429 when the binding refuses a request. Cloudflare
counts approximately per location. To check the exact local counters after `hermet build`, use a fresh
local database (this resets the sample's local default storage).

```sh
sh ../../scripts/with-hermet-dev.sh 8788 /products default python3 ../../scripts/check-sample-limits.py
```

## Running it

The shop has one D1 database (binding `DB`): the products, the purge queue, the carts and the recent views are tables in it. The shop is configured in `cloudflare.rs` and has no `wrangler.toml`.

```sh
hermet dev --port 8788
```

`hermet dev` builds the shop and serves it with workerd alone (no Node.js, no Wrangler, nothing sent to Cloudflare). It applies the files of `db/migrations/DB/` to the local database, so there is no database step. Local D1 and KV data stay in `.hermet/dev/default/state` (`--fresh` empties it). It keeps the terminal busy, so open pages in a browser or from another terminal. Press Ctrl+C to stop it.

The sample's scheduled job does not run on its schedule locally. `hermet dev cron` (in another terminal, in this folder) runs it once.

Only logged-in users can use the cart (the logged-in user determines whose cart it is).

The shop keeps the last six distinct products each logged-in user viewed. The product page shows
the five most recent others. Revisiting a product moves it to the front. Migration 0006 removes
duplicates and older views from existing histories, including those of inactive users.

Open `http://127.0.0.1:8788/products`. Login is a demo: you only enter a name (the name `vip` makes you a VIP member).

The demo admin entry point for purging the cache (`/admin/purge`) requires an admin session. To start one, log in with the name set in the `ADMIN_NAME` variable. Without the variable, the entry point returns 404. Pass it locally with a line `ADMIN_NAME=<a name of 16 characters or more>` in `.dev.vars` (in this folder; not committed) and in production with `hermet secret put ADMIN_NAME`.

Changing `ADMIN_NAME` leaves existing admin sessions active. Removing it disables the entry point, but those sessions
can use it again if you restore a valid name before they expire. To revoke earlier admin sessions, sign in with
the new name and select **Log out of other devices**. This revokes sessions for the fixed user ID `@admin` before
starting a new one. Allow time for the change to reach all KV locations.

Browser tests (require Playwright and Chromium). `hermet dev` does not compress, so `ENCODING=identity` below only matters when the site is served by `wrangler dev` (which buffers the stream when it compresses):

```sh
ENCODING=identity node tests/shop.cjs      # list → product → cart → decrease → empty
ENCODING=identity node tests/members.cjs   # members-only pages, login, logout
ENCODING=identity node tests/forms.cjs     # forms, Origin checks, the JSON API
ENCODING=identity node tests/browser.cjs   # shared HTML, Server Islands, Client Islands (light DOM), CSP, Trusted Types
ADMIN_NAME=<admin name> node tests/offers.cjs   # shared HTML per member type (against a production URL, also caching and purge)
ADMIN_NAME=<admin name> node tests/session.cjs  # sessions (forged cookies, cookie format, ID rotation, logout, revoking all sessions)
ADMIN_NAME=<admin name> node tests/pages.cjs    # every page renders; path normalization (in production, also purging a path containing ,)
node tests/middleware.cjs                  # middleware (deny, add headers)
node tests/redirect.cjs                    # redirecting by user preference (redirect_with)
node tests/session-race.cjs                # an old ID is not accepted even if the session is written back after logout (writes KV directly)
node tests/body-limit.cjs                  # the body limit (64 KiB) also applies to requests without a length
node tests/head.cjs                        # HEAD does not start Islands (counts rows in the D1 history)
node tests/sold-out.cjs                    # adding a product that is out of stock: 303 back to its page (which says sold out), nothing added; the JSON API 400
node tests/islands.cjs                     # each page's Server Islands once and all /checks/ URLs absent
node tests/login-next.cjs                  # logging in from the header link returns to the original page (path and query)
node tests/relogin.cjs                     # log out from another device and log in again (start right after revocation, user tag swap)
node tests/session-ttl.cjs                 # shortening the configured TTL also expires earlier sessions at that length (writes KV directly)
```

Only the local test Worker registers the pages under `/checks/`. Start it with `hermet dev --mode local-checks --port 8788`, then run these checks from the shop folder in a second terminal.

```sh
BUILD=local-checks node tests/islands.cjs  # also checks the page with one Island registered twice
node tests/direct.cjs                      # direct and context page loads
node tests/island-timeout.cjs              # only the slow Island times out
```

The tests that read or write D1 or KV directly (`head`, `sold-out`, `islands`, `relogin`, `session-race`, `session-ttl`) go through `tests/store.cjs`: against a local URL it calls `hermet dev d1 DB "<SQL>"` and `hermet dev kv SESSIONS …` on the running `hermet dev` (run the tests in this folder with `hermet` on `PATH`).

Pass a deployed URL as an argument to run the same tests against production. There, `tests/store.cjs` reaches the production D1 and KV with `npx --yes wrangler@4.172.1 … --remote` (the shop has no `package.json`; the version is pinned in that file), which needs Node.js and a Cloudflare API token.

For the differences between a local run and production (caching, purge, compression), see "Local vs. production" in the repository README.

## Deploying

This sample sets `.preview_urls(false)` in `cloudflare.rs` to keep older Worker versions with earlier session keys off preview URLs.
After deploying, check for `preview URLs: disabled`. The regular `workers.dev` URL stays available.
Before enabling previews or rolling back, check which keys and storage those versions can use.

The shop serves its Client Island JS from Static Assets (Hermet adds the public directory to the configuration). It is deployed by manually running the GitHub Actions workflow "Deploy shop sample" (`docs/ci-examples/deploy-shop.yml`).

1. In the repository's "Actions" tab, select "Deploy shop sample".
2. Click "Run workflow", choose the branch to deploy, and run it.
3. The build job (`hermet build`: configuration check, build, public-directory check, build record) produces the artifacts, and the deploy job uploads them with `hermet deploy --no-build`. The `hermet` command uses neither Node.js nor Wrangler; the deploy job runs one script on Node.js, which checks the artifacts and copies them into its checkout. Three things are handed over: `build/`, `.hermet/public`, and `.hermet/build-record.json`.
4. When it finishes, the run's "Summary" shows the commit used and the `hermet deploy` result (target, public files, workers.dev URL).

The required settings are the same as for the law sample: the secret `CLOUDFLARE_API_TOKEN` (an API token that can edit Workers scripts) and the variable `CLOUDFLARE_ACCOUNT_ID` (repository Settings → Secrets and variables → Actions).

To switch a database that already holds the earlier Japanese product data to the English data, run `db/translate-catalog-2026-11-23.sql` (a new database gets the English data from `db/migrations/DB/`). It updates only the product text by ID (prices, stock, and the products 7–106 used by the measurement scripts are kept) and queues a purge of the `catalog` tag, which the scheduled job runs within a minute.

You can also run `hermet deploy` from your machine. Behind a proxy that rewrites the Authorization header in transit, however, the static file upload fails with 401 (the Claude Code working environment was one such case; production then stays on the previous version).

Adding a sold-out product to the cart purges nothing: the form answers the usual 303, and a cached page that still offers the product is replaced when its cache time ends (5 minutes). Purging belongs to whoever changes the stock (`/admin/purge`, or a row in `hermet_purge_queue` written with the update): a form any logged-in visitor can send must not be able to use up the site's purge limit. For two days the form did purge, and migration 0004 added a column for limiting that; migration 0005 drops it again (applied SQL is not edited).

The tables are the files of `db/migrations/DB/` (`hermet d1 migrate DB`; the deploy workflow checks that none is left to apply). Production's tables were made by hand before there were migration files, so its three files were recorded as applied without being run (`hermet d1 migrate DB --mark-applied`, 2026-11-28: the six tables and indexes were the same in the database as in the files; the sample rows of `0002` cannot be compared and were there already).

Production's database is `hermet-shop-catalog`. Until 2026-11-28 the sample had two (the products in it, the users' rows
in `hermet-shop-users`). The move, done by hand through the D1 API: the users' tables and indexes were created in
`hermet-shop-catalog` with the statements of what is now `db/migrations/DB/0003_users.sql`, their rows were copied (cart_items 338, recent_views 2,841;
the counts were compared after), the Worker was deployed with the one binding, and `hermet-shop-users` was deleted. The
two Workers used for comparison (`hermet-shop-ssr`, `hermet-shop-vinext`) shared this database and the session KV; with the V12
measurement done, both Workers were deleted on 2026-11-28, and `examples/shop-ssr` and `tests/v12.cjs` were removed (they are in the Git history).
