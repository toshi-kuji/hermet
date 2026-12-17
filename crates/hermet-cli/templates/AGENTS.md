# Notes for AI coding agents

This site is built with Hermet, a Rust web framework for Cloudflare Workers.
Hermet is new: do not assume that it works like another framework. These are
the points that differ.

## How a site is written

- A page with values has an HTML template (`src/pages/home.html`), a type
  bound with `hermet::template!`, and a `load` (`src/pages/home.rs`). For a
  page with no values and no Server Island placeholder, you can use
  `hermet::html!("pages/terms.html")` in the manifest.
- Register routes in `src/manifest.rs`. Use `.until_deploy()` or `.cache(…)`
  for request-time rendering, or `.prerender()` to render at build time.
- Pages can also come from a folder of Markdown files, at build time:
  `.markdown(…)` in the manifest. The folder's `style.css` and `layout.html`
  (its `<style>`, its `<script>`) change them. HTML in Markdown stops the build.
- A page's `load` takes only `Shared` (data that everyone shares), `RouteParams`
  (the parts of the path) and `Member` (the member type). It does not receive
  the query string, cookies or the session: its HTML is cached and served to
  everyone.
- Content that differs per user or per request (who is signed in, a cart, a
  value of the query string) is a Server Island: a component wired in a
  template's `islands { … }`.
- Behavior in the browser is a Client Island: an HTML file in `src/components/`
  with one `<script type="module">`. Do not make the browser parse a string as
  HTML there (`innerHTML`).
- Forms and APIs are registered in the manifest (`.form(…)`, `.api(…)`). The
  path of a form or of a POST API is fixed: send an ID in the body.
- The Cloudflare configuration is `cloudflare.rs`. Do not add `wrangler.toml`:
  every `hermet` command stops when that file is there.

## Commands

- `hermet check`: checks the site without compiling its code. Run it first.
- `hermet check --full`: compiles the code too. Run it before you finish.
- `hermet build`: runs the checks and builds the Worker.
- `hermet dev`: builds the site and serves it on this machine.
- `hermet update`: moves the site to the version of the installed `hermet`.
  Do not edit the Hermet lines of `Cargo.toml` by hand.

## Before you write something these notes do not cover

Read [the whole guide](https://hermet.build/llms-full.txt) first, for example
before a form, a login, a Server Island or a deploy. The
[README of Hermet](https://github.com/toshi-kuji/hermet) has the full rules of
each feature. When `hermet check` or the build stops, it says what to change.
