# The Hermet website

The website of Hermet, built with Hermet: the crates of this repository at the same commit (`Cargo.toml` names
them by path), so the site always uses the Hermet it describes.

| URL | Page |
|---|---|
| `/` | The landing page |
| `/guide` | Getting started: what the guide is, and its contents |
| `/guide/{chapter}` | One chapter of the guide per page (22 chapters) |
| `/faq` | Questions and answers: one heading per question, and a list of links to them at the top |
| `/security` | How Hermet handles caching, authentication and browser security |
| `/book/`, `/ja/book/` | The Beginner’s Book in English and Japanese, with the contents on each cover |

Every page is the same for every visitor, so all of it is shared HTML, generated at build time (static generation,
with the render program in the site's own package). What moves is done by Client Islands in the browser.
The manifest (`src/manifest.rs`) says which pages are generated, and the render program in `src/bin/render.rs` prepares the book,
renders the site and writes the two guide files for AI agents.

## Build and look at it

```sh
rustup target add wasm32-unknown-unknown
cargo install --path crates/hermet-cli --locked   # the hermet command of this checkout (run at the repository root)
cd website
hermet check                 # configuration, templates, CSS, Client Island JS
hermet build                 # the Worker, then the pages, natively: .hermet/public
hermet dev --no-build        # serves it at http://127.0.0.1:8787, with the pages' headers (their CSP included)
```

A site outside this repository depends on a released Hermet instead (`hermet new` writes that): install the CLI with
`cargo install hermet-cli --version 0.15.0 --locked`.

## What is where

| Path | Contents |
|---|---|
| `cloudflare.rs` | The configuration: a static generation site, no storage. `.public_origin("https://hermet.build")` puts a canonical URL on every page and makes static generation write `sitemap.xml` |
| `src/pages/home.rs`, `home.html` | The landing page: its words by language, its HTML and the CSS of its layout |
| `src/pages/faq.rs`, `faq.html`, `faq/` | Questions and answers: the questions and their answers are in `faq/questions.rs`, in both languages, and the page and the list of links at the top are made from them |
| `src/pages/security.rs`, `security.html`, `security/` | The security page: its text is in `security.rs`, by language |
| `src/pages/guide.rs`, `guide/index.html`, `guide/chapter.html` | The guide: the list of chapters (`CHAPTERS`), the front page, and the page a chapter is shown in |
| `src/manifest.rs` | The pages, and the languages of the site (`Lang`) with the links between them |
| `src/components/` | The components. `mod.rs` lists them. `site_header.html` is the header outside the book |
| `src/components/guide/chapters/` | The text of the guide, one HTML file per chapter, in English |
| `src/components/guide/chapters/ja/` | The Japanese of each chapter, one file of words per chapter (see [Languages](#languages)) |
| `src/components/guide/`, `guide.rs` | The guide's contents list and the links between chapters |
| `src/global.css` | Fonts, the design tokens, the classes of the Hermet design system (`hm-*`), and the classes of the guide's text (`doc`, `doc-*`) |
| `src/bin/render.rs` | The render program `hermet build` runs to write the pages |
| `assets/` | The logo (two rasters, one per theme), illustrations and fonts |
| `public/` | Files served under their own names: the icons (`favicon.svg`, `favicon.ico`, `apple-touch-icon.png`), the web app manifest of the book (`book.webmanifest`) and its icons (`icons/`), `robots.txt` (it names the sitemap), and the sharing images (`og-en.png`, `og-ja.png`, `og-book-en.png` and `og-book-ja.png`). Keep `og.png` for existing links |
| `art/og.html`, `art/og-book.html` | Sources for the sharing images. Capture the viewport at 1200×630 with a device pixel ratio of 1. Open either file for English or append `#ja` for Japanese with Noto Sans CJK JP installed. The illustrations are `assets/img/desk.svg` and `assets/img/hidamari.svg`. |
| `art/book-icon.svg` | Source for the icons of the book's app (`public/icons/`): the hermit crab of `assets/img/desk.svg`. `book-maskable-512.png` is square, with no border and a smaller crab, because Android cuts it to its own shape. |

The Client Islands:

| Element | File | What it does |
|---|---|---|
| `<x-theme-toggle>` | `theme_toggle.html` | Switches light and dark; the choice is `data-theme` on `<html>` |
| `<x-headline>` | `headline.html` (a script alone) | Shows one of the three headlines per visit; `#for-workers`, `#for-rust` or `#for-ai` in the address fixes it |
| `<x-stage>` | `stage.html` (a script alone) | The clock a demo plays on, and its play button: play, pause, resume |
| `<x-island-demo>` | `island_demo.html` | 01: Server Islands arriving after the shared HTML, as a reproduction in the browser |
| `<x-terminal>` | `terminal.html` | 02: the commands from a new site to a deploy, typed |
| `<x-code-check>` | `code_check.html` | 03: code written, stopped by the check, and written again |
| `<x-copy-code>` | `start_commands.html` | Copies the commands to start with |
| `<x-guide-search>` | `guide/search.html` | Filters chapter titles from the guide contents in a keyboard-accessible dialog |
| `<x-outline>` | `guide/outline.html` | Tracks the current heading in the static page outline on wide screens |
| `<x-code>` | `code_copy.html` (a script alone) | Adds the Copy button to a code sample of the guide |

State is in `data-*` attributes, which the CSS selects on; no class is toggled from JS.

What the demos show is real: the terminal's lines are output of the `hermet` CLI, and the code and the compiler error
of 03 come from a site made with `hermet new`, with the mistake made and then fixed in it. Lines are shortened, and a
shortened place is marked "…". The island demo is a reproduction (the landing page has no Server Island: it is generated at
build time); the shop sample streams real ones.

The landing page uses the desk from the sharing image and the bookstore from the book cover. The desk and its
animated screen share one dark theme filter. Keep the captions outside that filter so they use the site's text
colors in either theme. With reduced motion, all three islands appear on the screen immediately.

## The Beginner’s Book

Edit the Markdown in `docs/beginners-book/en/` and `docs/beginners-book/ja/` at the repository root.
Use the same relative path in each language and list each section in its edition’s `contents.md` in reading order.
For example, `chapter-01/01-01.md` becomes `/book/chapter-01/01-01/` and `/ja/book/chapter-01/01-01/`.

The render program prepares a temporary Markdown folder in `.hermet/book/` with titles and ordering from the
manuscripts. Hermet’s Markdown renderer converts it at build time. The page function in `src/pages/book.rs`
uses the language of the page for the contents and navigation, and `url_in` for the other edition.
For the pages outside the book, see [Languages](#languages).

The book keeps the text diagrams in the manuscripts so readers can also follow them on GitHub.
For the website, the render program draws the diagrams listed in `src/pages/book/diagrams.txt` as SVG.
To add one, put a fenced `text` block immediately before its numbered caption in both editions and
add its number to the list. The build checks that each number occurs once in each edition.
Tables, code samples, command output and unlisted text blocks stay selectable. Wide diagrams scroll
within their frame on small screens. Some figures use custom illustrations in `art/figures/`. The render
program writes both the custom illustrations and the diagrams it draws from the manuscripts to
`/assets/figures/` with 16-character SHA-256 content hashes in their filenames, so they inherit
immutable caching from `/assets/*` alongside the `/*.svg` security headers. Each custom illustration has
a wide and a narrow SVG in both English and Japanese. When an example changes, update the artwork
and its descriptions in `src/pages/book/figures.rs`. The `illustrated` list in `tests/book.mjs`
checks that both layouts appear in both editions.

Run `hermet build` from `website/` after editing the manuscripts outside the site directory.
Run `node tests/book.mjs` to check the contents, diagrams, navigation, sitemap and sharing metadata in both editions.

The Website build on pull requests and pushes to main also checks the shared practice files once for both editions.
It uses the `hermet` command and the crates of this checkout, so a change to Hermet that breaks the practice files fails
in the same pull request. Put the `hermet` built from `crates/hermet-cli` on `PATH`, then run `bash tests/book-practice.sh`
from `website/`. In a temporary directory it builds the manual of Chapter 33 and checks what its Service Worker stores.
Then it follows Section 2-7, checks and builds the site, requests `/` and `/about` on
`hermet dev`, then checks the diagnostic for a missing component.
It needs no Cloudflare account and does not run the later exercises.

### Installing the book as an app

`public/book.webmanifest` lets a reader install the book, in both languages, as one app. It opens on the English cover.
Only the pages of the book link to it (`src/pages/book.html`). Its scope is `/`, because `/book/` and `/ja/book/` have
no other folder in common: with a narrower one, one of the languages would be outside the app. The site has no Service
Worker: the app shows pages from the network, as a browser tab does, and does not work offline.

Run `node tests/book-app.mjs` after `hermet build`: it checks which pages have the link, and the sizes of the icons.

## Languages

The site is in English (the default, with no prefix) and Japanese (`/ja/…`), declared as `Lang` in `src/manifest.rs`.
Every page is in both. `llms.txt` and `llms-full.txt` are in English only.

- **Words in Rust** are written with `lang.pick("English", "日本語")`, where `lang` is `ctx.locale()`. A Client Island
  has no words of its own: the ones its script writes are in `data-*` attributes, filled from Rust in the same way.
- **Links between pages** in shared parts are made with `lang.link("/path")`: the page in the same language. A file in
  English only (`/llms.txt`) keeps its address. The header links to the same page in the other language.
- **A link from a Japanese page to a document in English**: write 「（英語）」 after it when the document is not going to be
  in Japanese in the next release, as for the repository's README and `SECURITY.md`.
- **A chapter of the guide is one HTML file, in English**, and `chapters/ja/<chapter>.txt` has its Japanese: each text
  of the chapter in English on one line, the Japanese on the next, and an empty line. The build replaces the texts,
  and the headings' ids, the tables and the code stay as they are. Each line of a comment in a code sample is a text
  too, and so is each label of a diagram (`<x-code class="doc-code doc-diagram">`). An element that is new in the
  chapters needs a template in `src/components/guide/translation/`. A page of an ordinary site does not need this:
  write its words with a `match` on the language, as Hermet's README says. The chapters are long running text with
  tables and code samples, and the file of words keeps one copy of those and shows which sentence has changed. The
  first three texts are always the chapter's name, title and summary in `CHAPTERS`. A text without words outside its
  code is not in the file.
- **After a change to a chapter in English**, change its Japanese too. The build stops while a text has no Japanese,
  and while the file has a text the chapter no longer has. The message shows each text as the file has to have it, on
  one line, with the marks below and `__…__` around the title of a note.
- **A page is one HTML file for both languages**, and its words are in Rust: in the arms of a `match` on the language,
  or side by side for the Q&A (`src/pages/faq/questions.rs`). Change both languages together. In the running text of
  the Q&A and the security page, write `` `code` ``, `**strong**` and `[a link](/path)` (`src/components/text.rs`): a
  link's path has no language, and goes to the Japanese page where there is one.
- **A new page is written in both languages**, and its path is in `TRANSLATED` in `src/manifest.rs`.
- Keep the `id` of each heading and the code of the samples as they are in English; the comments are in the page's
  language. Hermet writes the `hreflang` links and the sitemap entries.

Run `node tests/languages.mjs` after `hermet build`: it checks the language, sharing images, links, ids and code samples of
the pages outside the book, and that the links of Japanese pages go to Japanese pages.

## The guide

A chapter is two things: a row of `CHAPTERS` in `src/pages/guide.rs` (its URL, its name in the contents, its title,
its group) and a file in `src/components/guide/chapters/`. The URLs to generate, the contents on every page and the
links to the previous and the next chapter all come from that list.

In a chapter's file:

- headings start at `<h2>` (the title is the page's `<h1>`). Give each `<h2>` and `<h3>` a unique `id` in chapters
  with four or more headings. Static generation uses these for the “On this page” links shown from 1320px up.
- a link to another chapter is `/guide/<chapter>`, with `#<id>` for a place in it;
- a code sample is `<x-code class="doc-code">` around a `<pre>` whose code is already highlighted (the classes are
  the ones `fhl` writes; their colors are in `global.css`). With a file name above it: `data-file` on the element and
  a `<span class="doc-file">` before the `<pre>`;
- a placeholder shown as text is written with a character reference, `&#123;name}`: left as `{name}`, the template
  reads it as a field;
- a note is `<div class="doc-note">` (`data-kind="warn"` or `data-kind="example"` for the two special kinds), a table
  is inside `<div class="doc-table" role="region" tabindex="0" aria-label="…">` with `<th scope="col">` on column
  headers and `data-label` with the column name on every `<td>` (a test checks for it; no style reads it). On a
  narrow screen the table scrolls sideways inside the region. Numbered steps are `<ol class="doc-steps">`.

The guide names the version of Hermet it is written for; the top of `.github/workflows/release.yml` lists the places.

## Where it is served

[hermet.build](https://hermet.build), by Cloudflare: the Worker `hermet-website` and its Static Assets. Every page is a file there, so
a request for a page does not run the Worker; it answers only for a URL that has no file (404). The headers Hermet
writes for each page (`_headers`: the Content Security Policy among them) are applied.

`.github/workflows/website.yml` builds the site in one job, without a token, and uploads that build in a second job
with `hermet deploy --no-build`. The second job runs only when the workflow is started by hand on `main` (see
"Publishing" below). A pull request builds the site as a check before the merge; a push to `main` builds the merged
commit and keeps that build for 30 days; a run that publishes uploads the kept build of the same commit, and builds
only when there is none. The deploy job reads `WEBSITE_CLOUDFLARE_API_TOKEN` from the `website-production`
environment and `CLOUDFLARE_ACCOUNT_ID` from repository variables. See [Publishing from main](../.github/publishing.md)
for setup and migration.

The domain is not part of a deploy. `hermet.build` was assigned to the Worker once, in the Cloudflare dashboard
(Workers & Pages → `hermet-website` → Domains → Add Domain, with the subdomain left empty and "Production" chosen), which also makes the DNS
record and the certificate. `cloudflare.rs` here does not list the domain (`Worker::domains`), so a deploy leaves the
assignment as it is.
`cloudflare.rs` turns the Worker's `workers.dev` address and its preview URLs off, so the site answers only at the domains
assigned to it.

Cloudflare Web Analytics measures the visits: Cloudflare adds its script to the pages on `hermet.build`, and
`cloudflare.rs` says `.web_analytics()`, which puts the script's one host in the pages' Content Security Policy. It is
the only script on the site that is not the site's own.

## Fonts

`assets/fonts/` holds the latin subsets of Geist (variable) and IBM Plex Mono (400 and 500), taken from the
`@fontsource-variable/geist` 5.3.0 and `@fontsource/ibm-plex-mono` 5.3.0 packages. Both are under the SIL Open Font
License 1.1: `licenses/Geist-OFL.txt` and `licenses/IBM-Plex-Mono-OFL.txt`.

## Publishing

The site is published with a release of Hermet (the Release workflow publishes the site of the released commit), or
alone, by running the Website workflow by hand on `main`. Merging a change here publishes nothing by itself. The
steps of a release, the places that name the version among them, are at the top of
`.github/workflows/release.yml`.
