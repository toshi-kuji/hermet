# examples/knowledge-base

A knowledge base. One site that uses different Hermet entry points for different kinds of data:

| Data | Who sees it | Entry point | Cached |
|---|---|---|---|
| Published articles | Everyone | Pages: the list `/` and each article `/articles/{slug}`, rendered by the Shared Renderer from the `articles` table | Yes (an hour, or until purged by the `articles` tag) |
| A tag's articles in another order or on another page | Everyone | A Server Island of `/tags/{tag}` registered `with query("sort", "page")`. The page itself (newest first, page 1) is rendered by the Shared Renderer and cached | The page: yes. The Island's view: never |
| What a visitor searches for | That visitor | `Api::get("/api/search")`: a Client Island sends `?q=…`; the API reads the same shared data | Never |
| A user's own posts | That user | `Api::get(logged_in("/my/posts.csv"), …)`: needs a session; reads only that user's rows in the `posts` table | Never |

Pages do not receive the query string (their HTML is shared, so it cannot depend on what one visitor typed). That is why
the search is an API called from the browser, and why the list stays the same cached page whatever is searched.

The site has one database (D1), with a table for each kind of data: `articles`, `posts`, and Hermet's purge queue. It is declared
with `App::shared_d1`, so pages' Loads may read it (a single `SELECT`, and no session: a page cannot show one visitor's
rows); the search API, the CSV download and the forms use the same database through `bindings()`.

Stage 2 is posting, review and publishing: see below. The sample authors' posts and the first articles are sample data,
from `db/migrations/`.

## Request limits

The login form limits each connecting IP to about 30 attempts per minute, also when the visitor is signed in:
a login can give a new user ID, and a count by user ID would start again with each one.
`src/lib.rs` counts before the Gate, as for the posting form below. The search API has its own limit of 60 requests
per minute so a reader can refine a query without using the login allowance. The Gate counts it by user ID for a
signed-in visitor and by connecting IP for a guest. All return 429 when the binding refuses a request. Cloudflare
counts approximately per location. To check the exact local counters after `hermet build`, use a fresh
local database (this resets the sample's local default storage).

```sh
sh ../../scripts/with-hermet-dev.sh 8790 / default python3 ../../scripts/check-sample-limits.py
```

## The code

Small parts are in the folder of the one that uses them (the root README, "Where a part lives"): `src/pages/article/` has
the parts only the article page renders, `src/components/post_form/`, `tag_listing/` and `header/` the parts of those
components, and what several pages use is directly in `src/components/`. The types stay in the owner's `.rs`. Moving the
eleven part files changed no output: 14 responses of a deployed build (pages, Island fragments, a refused input coming
back; a guest and a writer) were byte for byte the same before and after, apart from the Islands' timing attribute
(c66ce0e).

- `src/manifest.rs`: the pages, the login forms, the search API and the download, in one place.
- `src/pages/home.rs`, `src/pages/article.rs`, `src/articles.rs`: the list and the articles, from the `articles` table through `Shared`.
- `src/pages/tag.rs`, `src/components/tag_listing.rs`, `src/tags.rs`: a tag's pages. The Load renders the default view
  inside the placeholder `data-island="articles"`; the Island gets `sort` and `page` from the page's query, returns `None`
  for the default view (nothing is sent, the cached listing stays), and otherwise the listing for that view, which
  replaces it. Its links are built with `Url::with_query` and leave defaults out, so the default view is always the plain
  path. A value that is not understood (`sort=x`, `page=abc`, page 0 or over 1000) is the default; a page past the end
  shows a note and a link back. Two articles per page, so the sample data has a second page. Without JS the default
  listing is what shows, whatever the query.
- `src/pages/route_check.rs` (`/checks/route-param/{id}`): for checks, and only in the build of mode `local-checks`
  (`hermet build --mode local-checks`, the `local-checks` feature): the production build has no such route. Its `load`
  requires `slug`, a name its route does not have, so it answers 500: what `RouteParams::require` does with a name that
  differs from the manifest's (the pages above use `params.require("tag")?` and `params.require("slug")?`).
- `src/components/search.html`: the search (a Client Island). Hidden without JS, where the full list is the page. With
  JS it sends the words to the API, writes the results with `textContent` into clones of a `<template>`, hides the full
  list while results are shown, and keeps the words in the page's `?q=` (a reload or Back shows them again).
- `src/api/search.rs` and `src/search.rs`: the API. `q` is required (400 without it); an empty or all-space `q` has no
  words and no results. At most 5 words from the first 100 characters; an article matches when every word is in its
  title, summary, body or tags (case is ignored for ASCII letters); newest first, at most 20. Each word is a bound
  parameter of the SQL, and `%` and `_` in a word match themselves.
- `src/api/posts.rs` and `src/csv.rs`: the CSV. Without a session Hermet answers 401 and never calls the handler. The
  rows are chosen by the session's user only. RFC 4180 (CRLF, quotes where needed), UTF-8 without a BOM; a field that a
  spreadsheet would read as a formula (`=`, `+`, `-`, `@`, a tab or a carriage return first) gets a leading `'`. Saved as
  `my-posts.csv`.
- `src/components/header.rs`: the header (a Server Island in the layout): logged in, the name (the editor is shown as `(editor)`), "My posts (CSV)" and
  "Log out"; a guest, "Log in".
- `src/api/auth.rs`, `src/session.rs`: the demo login (a name, no password). The sample posts belong to `alice`, `bob` and
  `carol`; any other name has no posts, and its CSV has only the header line.

## Posting, review and publishing (stage 2)

The site is one Worker. Anyone who logs in under a name of their own is a writer and can send
posts; a post stays `submitted`, on no public page, until the editor approves or rejects it. (Until 2026-11-28 this part was built
only for a second Worker, `hermet-knowledge-base-dev`, with its own database: it was there to try posting without
touching the demo, and is gone.)

What it does: a logged-in writer sends a post for review, and an input that fails the checks comes back with the
author's text and the reasons; the editor reads the submission and decides whether to publish or delete it.

- **Review and publishing** (`src/api/review.rs`, `src/pages/review.rs`, `src/components/review.rs`). A sent post is
  `submitted`. On `/review`, a Server Island reads up to 20 submissions per page in order of date and ID.
  The Island receives `?page=` and shows the full body of each submission as escaped text. Only the page shell is
  cached. Both forms return to the selected page. An empty page offers a link back to the first page.
  **Reject and delete** removes a submitted row permanently, including its entry in the writer's CSV, and frees
  one place under both storage limits. It needs the confirmation checkbox of that post, which has `autocomplete="off"`
  so that the browser's Back button cannot leave it ticked on another post. Repeating the
  rejection or rejecting a published post changes nothing.
  **Approve** writes the article and marks the post `published` in one transaction. The slug is the title's ASCII
  words and the post's ID (`post::slug`). Then it purges the `articles` tag, which the list, the tag pages and the
  article pages carry (a 404 cached for the new slug too).
- **Who may do what** (`src/manifest.rs`, `src/members.rs`). Writers get the posting pages and form, the editor the
  review page and both decision forms: both the pages and the forms are `only_for([…])`. A guest is sent to log in by
  both; another member type gets 403 from both, and the handler is not called. To start an editor session,
  log in with the name the Worker's Secret `EDITOR_NAME` holds (`hermet secret put EDITOR_NAME`;
  the name is not in the repository). `EDITOR_NAME` is not stored in the session or shown in the header: the editor is
  shown as `(editor)`, a label `valid_name` does not accept for writers. The login takes only a name, so whoever knows it is the editor: enough for a
  demo, not for a real site. An editor is not a writer.
  Changing or removing `EDITOR_NAME` affects future logins. Existing editor sessions keep their review, approval and rejection
  rights until logout, expiry (7 days) or revocation. To withdraw access sooner, a site based on this demo can call
  `revoke_user` for the fixed user ID `editor` from an authorized handler. The demo has no such handler.

- **Who an author is** (`src/api/auth.rs`). The login still takes only a name, so the name cannot be the owner: a
  writer's user ID is 128 random bits made at login, and the name is only shown. Two browsers that enter the
  same name are two authors. `alice`, `bob` and `carol` keep their fixed IDs (the sample posts) and are read-only
  (member `DEMO`): they do not get the posting pages or the form (403). A session cannot be returned to
  once it ends (log out, or 7 days), and its unpublished posts with it.
- **Posting limit** (`cloudflare.rs`, `src/lib.rs`). Before reading a session or body, the Gate counts each
  `POST /posts/new` by the connecting IP Cloudflare supplies in `CF-Connecting-IP`. The `POST_BRAKE` binding
  allows about 30 requests per 60 seconds per location. Writers sharing an IP share the count across logins.
  A refusal returns 429. As with `Limit::brake`, a temporary failure of the binding lets the request proceed.
  In `hermet dev` the count is exact and requests without the header share one counter.
- **Saving** (`src/api/posting.rs`, `src/post.rs`). The author is the session's user, never anything in the request.
  Only an input with no reason against it becomes a row of `posts`: the three texts are checked by the rules declared on `post::PostInput` (`#[derive(hermet::FormInput)]`), the tags by the site's own `post::tags_refused` (title up to 120 characters, summary 300, body
  5,000, up to 5 tags; lengths are counted in characters, `\r\n` as one). An author keeps at most 5 posts that are not
  published yet and the site 500: the statement that inserts the post checks both counts, so forms sent at once cannot pass a check made before
  either insert.
- **Validation or storage limit failures.** The form's handler answers with the posting page itself, status 422
  (`Reject::Invalid`, `InvalidPage::in_layout`): the page in the site's layout, the form holding the author's text and
  the reasons. Nothing is kept anywhere for it, and the response is `private, no-store`: nothing of an author's text is
  in the HTML the Shared Renderer caches. It is there without JS (the header Island of that page, like any Island, needs JS:
  with JS off it stays the guest's). Until 2026-11-28 a form could answer only with a 303, and the sample held the input
  in a table (`post_inputs`: one row per author, an hour, 500 authors at most) to show it on a second page through a
  Server Island; migration 0007 drops the table (apply it only after the build without the table is deployed: the build before it writes to the table on every refused input).
- The empty form (`/posts/new`) and the refused one are one template. A reason is shown only when there is one, the
  way Hermet shows something only sometimes: each note is a small template of its own (`src/components/post_form/`),
  and the form gets `Markup` with none or one of them (`Markup::each` over an `Option`). An element-level `if` in the
  template was tried on the title's reason and taken out again (8fc6a45, 4ede753; the root README, "Branches and loops
  are Rust").
- **A purge that cannot be done at once.** The approval purges the `articles` tag after its transaction. If the purge
  is refused by the rate limit or fails, the article is published all the same and the answer is still the 303: the
  purge goes into the queue (`App::purge_queue`, the table `hermet_purge_queue`, migration 0006) and the scheduled
  job, every minute, does it. Approving a published post again purges again; an ID that names no post purges nothing (a purge counts against a limit).

Checked against `hermet dev` with local storage (`sh tests/local.sh`; 2026-11-29; `tests/posting.py` 21 checks and
`tests/publishing.py` 18 with curl, `tests/posting-browser.cjs` 9 in Chromium (JS off and on), all passed). `hermet dev`
keeps a local stand-in for the Shared Renderer's cache and purge, so the checks of a HIT and of the purge run locally too (until
2026-11-28 the local run was `wrangler dev`, which has neither, and they were passed over). Cloudflare's own cache and
purge were seen on a deployed Worker (the second Worker, d3b4d57 and 79880f4, the same checks):

- Publishing: a writer's post is `submitted` and on no page; the editor's review page has it in the Island's fragment
  and not in the shared HTML; approval answers 303 and the article page is 200 at once, with the body, the author's
  name and the tag; the list and the tag's page, cached before the approval (a HIT), show the article after the purge;
  the search finds it; the author's CSV says `published` with the article's path; approving again leaves one article;
  an ID that is not one is 400.
- Who is refused: a guest is sent to log in by `/review` and by the approval form (also with the wrong
  content type: who may send it is decided first); a writer and a sample author get 403 from both; the editor gets 403
  from the posting form.
- A title of spaces with a 3,000-character body: 422 with the posting page, `private, no-store`, no draft; the form has
  the whole body and the reason under the title, and the layout's header Island comes with it; the page's shared HTML,
  asked for again, is byte for byte what it was (a HIT) and has none of the text. With the title fixed: 303 to
  `/posts/saved`, one post (`submitted`) in the author's CSV. In Chromium the same with JS off and with JS on.
- A second session under the same name does not see the post.
- A guest is sent to the login page by the page and by the form; `alice` gets 403 from both (`only_for`);
  a form from another site is 403.
- Markup typed into the fields comes back as text. A body of 5,001 Japanese characters is not saved and comes back
  whole with the reason; 5,000 is saved. A tag that is not a tag is not repaired.
- 8 forms sent at once by one new writer: exactly 5 posts; the other 3 are answered 422 with the limit as the reason.
- The purge queue in production (2026-11-28): a row put into `hermet_purge_queue` by hand was taken by the scheduled
  job within 100 seconds.
- Not checked: Firefox and Safari; a purge refused by the rate limit going into the queue by itself (the local stand-in
  has no rate limit, so that path is not reached locally).

## Build and test

```sh
cargo test --locked -p hermet-knowledge-base   # 24 tests: src/search.rs (words, SQL), src/csv.rs, src/tags.rs (tags, the query, links), src/post.rs (a post's checks, the slug), src/session.rs (the editor's label and name check)
hermet build                                   # the Worker
hermet-check-public                            # its public files (the Client Islands' JS)
```

The checks that only read run on a deployed site (they log in, and write nothing else):

```sh
python3 tests/reading.py <base URL>      # curl: pages, search API, CSV (logs in as the demo users)
node tests/browser.cjs <base URL>     # Chromium (Playwright): the search Island, the CSV download, JS off
```

The checks that write (posts, articles) run against `hermet dev` with local storage, so nothing of them
reaches a deployed site's review list or its articles. `hermet dev` needs neither Node.js nor Wrangler: it serves the build with
workerd (downloaded once), with local D1 and KV and a local stand-in for the Shared Renderer's cache and purge. (Of the checks
themselves, `tests/posting-browser.cjs` runs on Node.js with Playwright; the others are Python.) The editor's name is a
local value in `.dev.vars` (the script writes it; it is not committed):

```sh
sh tests/local.sh    # empty local storage with db/migrations/DB, then tests/posting.py, tests/publishing.py, tests/posting-browser.cjs
```

The local publishing checks use `hermet dev d1` to fill the queue to 500 unpublished posts. They check the
last page, rejection and reuse of both storage slots, and the posting limit across two writers on the same IP.

The checks build (`hermet build --mode local-checks`) also has a POST API and a GET API for the editor alone, a POST API for
any logged-in user and a count of their handlers' calls (`src/api/only_for_check.rs`), and a text and a file at
`logged_in(…)` and `only_for(…)`;
`tests/only-for.py` checks who may call an API with them:

```sh
hermet build --mode local-checks
KB_MODE=local-checks sh tests/local.sh python3 tests/only-for.py   # 114 checks
hermet build                                                       # back to the default build
```

- A guest gets 401, a writer and a sample author 403, the editor 200, on the POST API and on the GET API (HEAD as GET).
- A refused request does not call the handler: the count is the same before and after.
- Who may call is decided before the body and the query are looked at: a guest with the wrong content type, a 2 MB
  body or an undecodable query still gets 401, a writer with the wrong content type 403; the editor with the wrong
  content type gets 415. The Origin check comes before all of it: the editor's cookie from another site is 403.
- An API whose handler returns `Reject::Invalid` (a form's answer, with a page) answers a bare 422: none of the page.
- The text and the file whose path says who gets them answer the same statuses, for a Range request and for HEAD too,
  and are never cached.
- A handler that returns `None` answers 200 with `null` for JSON, and 404 for a text and a file.
- Checked locally 2026-12-23 (114 checks passed).

CI runs the first two of the writing checks and `tests/only-for.py` in its manual runs and on pull requests (`.github/workflows/ci.yml`, the job `samples`).

Checked on [hermet-knowledge-base.zushi323.workers.dev](https://hermet-knowledge-base.zushi323.workers.dev) (2026-11-28, after d3b4d57 was deployed, the build with one
database; `tests/reading.py` 42 checks, `tests/browser.cjs` 13, all passed; first after 36f8bd3). The
posting pages were not in that build (`/posts/new` was 404, for GET and for POST); the default build includes them
(see stage 2 above), and these two read-only scripts do not open them. The pages do carry the posting form's
13 lines of `global.css` (854 bytes a page; the build takes `global.css` whatever the mode): they came in with the
deploy of 13a129f, when six pages were compared before and after and differed by those lines alone.

What the checks saw:


- The list (7 articles) and an article are 200 from the Shared Renderer, and the second request of each is a HIT in its cache
  (`x-hermet-shared-renderer-cache`; the script asserts it). By hand, right after the deploy, an article no check had opened
  was a MISS, then a HIT. An unknown article is 404.
- A tag's pages: `/tags/cache` is a HIT with the newest two articles in the shared HTML and no fragment for the Island.
  With `?sort=oldest`, `?page=2` or both, the shared HTML is byte-for-byte the same (still a HIT) and the Island's
  fragment holds that view; an undeclared query (`utm_source`, a broken `x=%zz`), the default spelled out, and values not
  understood (`sort=<script>…`, `page=abc`) send no fragment; a broken `sort=%zz` is dropped alone and `page=2` still
  applies; `page=2&page=1` is page 2; a page past the end is a note, not an error; unknown or malformed tags are 404. In
  Chromium the listing is replaced, "Next" keeps the order, and without a query the Shared Renderer's listing stays untouched;
  with JS off, `?sort=oldest` shows the default listing.
- A required route value (`RouteParams::require`), by case:

  | Case | Result | Where it was checked |
  |---|---|---|
  | The right name, an article that exists | 200 | Production (`tests/reading.py`) |
  | The right name, an article that does not exist | 404 | Production (`tests/reading.py`) |
  | A page's `load` asking for a name its route does not have | 500, `private, no-store`, nothing of the reason in the body | Production, once, on 030c4be, when the check route was in the production build. It is now only in the `local-checks` build, and production answers 404 there (`tests/reading.py`; `KB_CHECKS=1` checks the 500 against a Worker of that build) |
  | The log says which name was asked for and which the route has | The text (`no route parameter "slag" (the route has: slug, num)`) is unit-tested; **the line in the production log was not read** | `cargo test -p hermet` |
- The search: "cache purge" finds the two articles that hold both words, newest first; "CSV" matches "csv" (case is
  ignored); "%" finds only the article that has a "%"; spaces alone give no words and no results; no `q` is 400; a request
  from another site is 403; every answer is `private, no-store`.
- The CSV: a guest gets 401. alice, bob and carol each get only their own posts (4, 3, 3 rows, newest first), as
  `text/csv; charset=utf-8`, saved as `my-posts.csv`, with CRLF, quoted commas and quotes, and carol's
  `-- notes on webhooks…` as `'-- notes…`; a name with no posts gets the header line alone. With alice's cookie, a request
  from another site is 403.
- In Chromium: the search Island shows the matches and hides the full list, keeps the words in `?q=` (a reload shows them
  again), shows typed markup as text; a search that fails after one that succeeded (the API made to fail) leaves no earlier
  results, only the full list and the message, with the new words in `?q=`; an empty search brings the list back; "My posts (CSV)" in the header downloads
  alice's file; no errors under the CSP and Trusted Types. With JS off, the search form is not shown and the full list
  is. (That check found the form shown anyway, because a class set `display`: `[hidden]` now wins, ac1e8d1.) Firefox and
  Safari not checked.

## Set up and deploy

This sample sets `.preview_urls(false)` in `cloudflare.rs` to keep older Worker versions with earlier session keys off preview URLs.
After deploying, check for `preview URLs: disabled`. The regular `workers.dev` URL stays available.
Before enabling previews or rolling back, check which keys and storage those versions can use.

1. Create the storage (outside Hermet: it binds storage that exists, it does not create it): a D1 database,
   and a KV namespace for sessions. Their IDs go in `cloudflare.rs`. (The demo's database is still called
   `hermet-kb-articles`, from when the sample had one database for the articles and one for the posts.)
2. Create the tables and the sample data: `CLOUDFLARE_API_TOKEN=… hermet d1 migrate DB` (`--plan` first shows the
   database and the files, and writes nothing). Do this before the deploy, and again before deploying a build that
   needs a new table: the Worker has a scheduled job every minute that reads the purge queue's table (migration 0006),
   and a Worker deployed before its table exists logs "no such table" each minute until the migration is applied (as
   happened once here, 2026-11-28; pages and forms were not affected). The deploy workflow checks this
   (`hermet d1 migrate DB --check` before the deploy: it stops if a file is not applied, and writes nothing). A migration
   that drops a table is the other way round, after the deploy of the build that no longer uses it (0007): run the
   workflow with `deploy_before_migrations`, then apply the migration.
   The comments in the first migration files describe the design of their time (0001 and 0002 speak of a second database
   and of a scheduled job that copies approved posts; 0004 of the table that held refused inputs). They are left as they
   are: an applied file is not edited (its SHA-256 is recorded, and `hermet d1 migrate` stops on a changed one).
3. Deploy with `docs/ci-examples/deploy-knowledge-base.yml` (manual; `hermet deploy --no-build`), or `hermet deploy`
   from this folder.
4. Set the editor's name on the deployed Worker: `CLOUDFLARE_API_TOKEN=… hermet secret put EDITOR_NAME` (the value on
   standard input). Until it is set, nobody is the editor and posts wait as `submitted`.