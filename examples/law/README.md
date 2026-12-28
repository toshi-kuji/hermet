# Statute reader (the second Hermet sample)

A partial rebuild in Hermet of the basic ideas behind houbun-app, an app for reading Japanese statutes (it uses none of houbun-app's code).

- Statute text (the list, tables of contents, articles) is HTML that is the same for everyone: the Worker renders it on request (SSR) and Workers Cache keeps it.
- Per-user content (login state, favorite articles) is layered on top with Server Islands. No user-derived value goes into the shared HTML.
- The text is not stored as HTML. The paragraph and item structure is stored as JSON in D1 and rendered with Hermet templates (trusted HTML is not used).
- The serif typeface for the text (Noto Serif JP) and the mark image are served from the same site as static files under `static/` (Static Assets; no connection to Google or any other site).

| Path | Contents | Cache |
|---|---|---|
| `/laws` | List of statutes | Workers Cache, 1 hour (tag `laws`) |
| `/law/{slug}` | Preamble and table of contents, your favorites (Island) | Workers Cache, 1 hour (tags `laws`, `law-{slug}`) |
| `/law/{slug}/{num}` | An article, favorite button (Island) | Workers Cache, 1 hour (same tags) |
| `/login` | Demo login (enter a name only) | Until deploy |
| `POST /favorites/toggle` | Add or remove a favorite (PRG) | — |

## Request limits

The login form limits each connecting IP to about 30 attempts per minute, also when the visitor is signed in:
a login can give a new user ID, and a count by user ID would start again with each one.
`src/lib.rs` counts before the Gate. The favorites form allows 60 updates per minute in a separate counter so a
reader can save several articles in sequence. The Gate counts it by user ID for a signed-in visitor and by
connecting IP for a guest. Both return 429 when the binding refuses a request. Cloudflare
counts approximately per location. To check the exact local counters after `hermet build`, use a fresh
local database (this resets the sample's local default storage).

```sh
sh ../../scripts/with-hermet-dev.sh 8789 /login default python3 ../../scripts/check-sample-limits.py
```

## Creating the data

Fetch the XML of the revision currently in force from the e-Gov Law API v2 and convert it to SQL (the example is the Constitution of Japan).

```sh
# Find the law_revision_id of the revision currently in force in the revision list
curl -s "https://laws.e-gov.go.jp/api/2/law_revisions/%E6%98%AD%E5%92%8C%E4%BA%8C%E5%8D%81%E4%B8%80%E5%B9%B4%E6%86%B2%E6%B3%95?response_format=json"
# The XML of the text
curl -s "https://laws.e-gov.go.jp/api/2/law_data/321CONSTITUTION_19470503_000000000000000?response_format=xml&law_full_text_format=xml" -o kenpo.xml
node tools/egov-to-sql.cjs kenpo 1 kenpo.xml > db/law-kenpo.sql
```

`db/law-kenpo.sql` is checked into the repository.

As an example of a large statute, you can also load the Civil Code (1,173 articles, 192 table-of-contents entries, five levels of parts, chapters, sections, subsections, and divisions; used by `tests/law-big.cjs`). Its SQL is about 1.4 MB, so it is not in the repository; generate it from a specific revision.

```sh
curl -s "https://laws.e-gov.go.jp/api/2/law_data/129AC0000000089_20260624_508AC0000000045?response_format=xml&law_full_text_format=xml" -o minpo.xml
node tools/egov-to-sql.cjs minpo 2 minpo.xml > minpo.sql
hermet dev d1 DB --file minpo.sql      # into the local database of the running hermet dev
```

Article numbers are taken from `Num` in the XML as is. A branch number looks like `3_2` (Article 3-2) and a deleted range like `38:84` (Articles 38 through 84); both become URL paths. For ruby annotations, only the base text is kept. Supplementary provisions are not included.

## Running it

The prerequisites are the same as "Prerequisites" in the repository README.

```sh
cd examples/law
sh tools/fonts.sh     # puts the serif fonts in static/fonts/ (fetched from the npm registry, SHA-512 verified; the fonts are not in the repository)
hermet dev --port 8789                      # builds, applies db/migrations/DB/ to the local database, and serves with workerd alone
# in another terminal, in this folder:
hermet dev d1 DB --file db/law-kenpo.sql    # the statute's data (all of the file, or none of it)
hermet dev r2 AUDIO put kenpo/1.mp3 --path kenpo-1.mp3 --content-type audio/mpeg          # the read-aloud of tests/audio.cjs
hermet dev r2 AUDIO put shared/kenpo/1.mp3 --path kenpo-1.mp3 --content-type audio/mpeg   # the public one of tests/audio-shared.cjs
```

Neither Node.js nor Wrangler is needed to run it (the tests are Node.js scripts). The local D1, KV and R2 stay in `.hermet/dev/default/state`; `hermet dev --fresh` empties them.

Open `http://127.0.0.1:8789/laws`. Tests (require Playwright):

```sh
node tests/law.cjs                 # list → table of contents → article, log in and return, favorites, no user name in the shared HTML, CSP
node tests/islands.cjs             # each page's Server Islands once (an article: header and favorite; the contents: header and my-favorites)
node tests/law-big.cjs             # with the Civil Code loaded: five-level table of contents, branch numbers, deleted ranges, columns, sub-items, ruby, sitemap, size and timing
node tests/fonts.cjs               # opens pages with no browser cache and measures the number of fonts fetched, transfer size, and HTML size
node tests/form-redirect.cjs       # external form redirects (form_redirects): CSP, 500 for an undeclared destination, the browser arrives at the shop page
# A secret registered only in a webhook's .or() is also unreadable from Bindings (local only; the value goes only into a test Worker)
#   hermet build --mode local-checks
#   add DEMO_OR_ONLY=whsec_or_only_local and DEMO_PLAIN_VAR=plain to .dev.vars, then: hermet dev --mode local-checks --port 8789
node tests/webhook-or-only.cjs
```

This sample sets `.preview_urls(false)` in `cloudflare.rs` to keep older Worker versions with earlier session keys off preview URLs.
After deploying, check for `preview URLs: disabled`. The regular `workers.dev` URL stays available.
Before enabling previews or rolling back, check which keys and storage those versions can use.

The sample has one D1 database, `hermet-law-data`: the statutes and the users' data are tables in it. The session KV is separate from the shop's.

The tables are the files of `db/migrations/DB/` (`hermet d1 migrate DB`; the deploy workflow checks that none is left to apply; the statutes' text, `db/law-kenpo.sql`, is data and is loaded apart). Production's tables were made by hand before there were migration files, so its two files were recorded as applied without being run (`hermet d1 migrate DB --mark-applied`, 2026-11-28: the twelve tables and indexes were the same in the database as in the files).

Until 2026-11-28 the sample had two databases (the statutes in `hermet-law-data`, the users' rows in `hermet-law-users`).
The move, done by hand through the D1 API: the users' tables and index were created in `hermet-law-data` with the
statements of what is now `db/migrations/DB/0002_users.sql`, their rows were copied (favorites 5, plans 13, provider_state 2, provider_subscriptions 54,
subscriptions 36, webhook_events 142, webhook_locks 0; the counts were compared after), the Worker was deployed with the
one binding, and `hermet-law-users` was deleted.

The fonts come from [@fontsource/noto-serif-jp](https://www.npmjs.com/package/@fontsource/noto-serif-jp) (SIL Open Font License 1.1).
