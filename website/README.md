# The Hermet website

The landing page of Hermet, built with Hermet (the released `v0.1.0`, named in `Cargo.toml`).

The page is the same for every visitor, so all of it is shared HTML, generated at build time (static generation,
with the render program in the site's own package). What moves on it is done by Client Islands in the browser.

The site is written for `v0.1.0`, where the render program (`src/bin/render.rs`, `prerender` in `src/lib.rs`) repeats by
hand what the manifest says, and the page has a `view()` beside its `load()`. Since 2026-11-30 Hermet's `main` branch
generates from the manifest alone (`hermet::render_main!`, as `examples/prerender-worker` there). This site moves to that
form with the next release: do not copy the render program from here.

## Build and look at it

```sh
rustup target add wasm32-unknown-unknown
cargo install --git https://github.com/toshi-kuji/hermet --tag v0.1.0 hermet-cli --locked   # the hermet command
cd website
hermet check                 # configuration, templates, CSS, Client Island JS
hermet build                 # the Worker, then the page, natively: .hermet/public
hermet dev --no-build        # serves it at http://127.0.0.1:8787, with the page's headers (its CSP included)
```

## What is where

| Path | Contents |
|---|---|
| `cloudflare.rs` | The configuration: a static generation site, no storage |
| `src/pages/home.rs`, `home.html` | The page: its view, its HTML and the CSS of its layout |
| `src/components/` | The components. `mod.rs` lists them |
| `src/global.css` | Fonts, the design tokens, and the classes of the Hermet design system (`hm-*`) |
| `src/bin/render.rs` | The render program `hermet build` runs to write the page |
| `static/` | The logo (two rasters, one per theme) and the fonts |
| `tools/github-pages.sh` | Prepares the built site for GitHub Pages (below) |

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

State is in `data-*` attributes, which the CSS selects on; no class is toggled from JS.

What the demos show is real: the terminal's lines are output of the `hermet` CLI, and the code and the compiler error
of 03 come from a site made with `hermet new`, with the mistake made and then fixed in it. Lines are shortened, and a
shortened place is marked "…". The island demo is a reproduction (the page has no Server Island: it is generated at
build time); the shop sample streams real ones.

## GitHub Pages

`.github/workflows/website.yml` builds the site with the `hermet` CLI and, on `main`, publishes it to GitHub Pages.

GitHub Pages serves a repository's site from `https://<owner>.github.io/<repository>/`, not from the root of a host,
and reads no `_headers`. So the workflow runs `tools/github-pages.sh` on the build: it copies `.hermet/public`, turns
the addresses Hermet writes from the root (`/assets/…`, `/static/…`) into relative ones, and leaves `_headers` out.
On GitHub Pages the page's Content Security Policy is therefore not applied.

This is a first home. On its own host (`hermet.app`) the site is served from the root by Cloudflare, with `_headers`
applied, and the script is not needed.

## Fonts

`static/fonts/` holds the latin subsets of Geist (variable) and IBM Plex Mono (400 and 500), taken from the
`@fontsource-variable/geist` 5.3.0 and `@fontsource/ibm-plex-mono` 5.3.0 packages. Both are under the SIL Open Font
License 1.1: `licenses/Geist-OFL.txt` and `licenses/IBM-Plex-Mono-OFL.txt`.

## Moving to a new release of Hermet

The version is written in four places, and they move together: the three dependencies in `Cargo.toml` (then
`cargo update` for `Cargo.lock`), `HERMET_TAG` in `.github/workflows/website.yml`, the install line the page shows
(`src/components/start_commands.html`), and the install line above.
