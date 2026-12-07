# Notes for AI coding agents

This site is built with Hermet, a Rust web framework for Cloudflare Workers.
Hermet is new: do not assume that it works like another framework. These are
the points that differ.

## How a site is written

- A page is three things: an HTML template (`src/pages/home.html`), a Rust type
  bound to it with `hermet::template!`, and a `load` function that returns the
  type (`src/pages/home.rs`).
- Routes are written in the manifest (`src/manifest.rs`), not given by file
  names. Each page chooses there how long it is cached (`.until_deploy()`,
  `.cache(…)`).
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
- A component without Rust logic needs no Rust file of its own. Put its type
  and `hermet::template!` line in the Rust file of the page or component
  that uses it, and its HTML in `src/pages/<page>/` or
  `src/components/<component>/`. If several use it, or it is a Client Island,
  the recommended place is `src/components/mod.rs`, with its HTML in
  `src/components/`. Declare that folder in `src/lib.rs`: `mod components;`.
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
