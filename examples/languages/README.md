# examples/languages

A site in two languages, English and Japanese, with a prefix on every language (`/en/…`, `/ja/…`). Its posts are
generated at build time, each in the languages it was written in: post `a` in both, `b` in English only, `c` in
Japanese only. A post's URL in a language it was not written in is a 404, with no page of another language in its
place. A path without a language (`/posts/a`) is redirected to the visitor's language among those the post was
written in. A generated page in both languages names each of them for search engines (`hreflang` and `x-default`), and
a page in one language names none. A folder of Markdown, `content/docs/`, has a folder per language: its pages are at
`/en/docs/…` and `/ja/docs/…`, and one page of each language has no translation.

Not deployed. It is the code to read for a site in more than one language, and `tests/local.py` checks it on
`hermet dev`.

| File | What it is |
|---|---|
| `cloudflare.rs` | Mode default: static generation and the public origin (for the canonical URLs, the `hreflang` links and `sitemap.xml`). Mode local-checks: the same site with the routes for checks, built without static generation |
| `src/lang.rs` | The languages: `#[derive(hermet::Locale)]`, `#[locale(prefix = "all")]` |
| `src/posts.rs` | The posts and their texts in each language, and the list of URLs to generate: each post in each language it was written in, made with `Lang::url` |
| `src/manifest.rs` | `App<Lang>` with `.locales()`: the top page (`.prerender()`), the posts (`.prerender_each(posts::urls)`), a page rendered on request with a Server Island, a page at its path only (`.unlocalized()`), and the folder of Markdown (`App::markdown`, in the standard page) |
| `content/docs/en/`, `content/docs/ja/` | The pages of the folder of Markdown in each language. `english-only.md` is in `en/` only, and `japanese-only.md` in `ja/` only: the build writes a warning for each |
| `src/pages/` | The pages. A page in languages writes `<html lang="{hermet:lang}" dir="{hermet:dir}">`; the `.unlocalized()` page writes `lang="en"` as text |
| `src/components/greeting.rs` | A Server Island that reads the language of the page it is on (`context::ServerIsland<Lang>`) |
| `src/bin/render.rs` | The render program (`hermet::render_main!`), which writes the generated pages |
| `src/checks.rs` | Only in mode local-checks (feature `local-checks`): an API, a webhook and a WebSocket route. They keep the URLs they have on a site without languages |
| `tests/local.py` | The site on `hermet dev`, in both modes |

## What happens

1. `hermet build` runs the render program. It writes `/en` and `/ja` (the top page in each language), and each URL
   of `posts::urls`: `/en/posts/a`, `/ja/posts/a`, `/en/posts/b`, `/ja/posts/c`. Each page is written in the language
   of its URL: its `load` reads it with `ctx.locale()`.
2. The render program also writes the languages each URL of the list was written in. Static generation puts them into
   the Worker (`build/hermet-langs.bin`, read by `build/hermet-langs.js`, which `build/index.js` imports).
3. `GET /ja/posts/a`: Static Assets answers with the generated page. `GET /ja/posts/b`: no page was generated there, so
   the Gate answers 404.
4. `GET /posts/b` with `Accept-Language: ja`: the Gate finds that `/posts/b` was written in English only, and
   redirects (302) to `/en/posts/b`. `GET /posts/zzz`: written in no language, so a 404, with no redirect.
5. `GET /ja/hello`: the Shared Renderer renders the page in Japanese, and the Server Island on it gets Japanese too.
6. The render program writes each file of `content/docs/en/` and `content/docs/ja/` at the URL of its language
   (`ja/start.md` is `/ja/docs/start/`), in that language, with a navigation of that language's pages. The paths of
   the folder's pages go into the record too: `GET /docs/start` with `Accept-Language: ja` is redirected to
   `/ja/docs/start/`, and `GET /docs/english-only` to `/en/docs/english-only/` whatever the visitor's language.

## Run it

```sh
hermet build
sh ../../scripts/with-hermet-dev.sh 8812 /en default python3 tests/local.py 8812

hermet build --mode local-checks
printf 'CHECKS_WEBHOOK_SECRET=whsec_local_test\n' > .dev.vars
sh ../../scripts/with-hermet-dev.sh 8812 /checks/api local-checks python3 tests/local.py 8812 local-checks
```

`tests/local.py` uses the WebSocket client of `examples/websocket-checks/tests/ws.py`. Nothing reaches Cloudflare.
