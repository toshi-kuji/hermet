# Working on a Hermet site

Hermet is a Rust web framework for Cloudflare Workers.

## Where data and behavior belong

- Shared HTML can be cached. A page's `load` takes one `hermet::context` type
  (`Page`, `BundledPage`, `MemberPage`…), or nothing: `load()`. It cannot read
  cookies, the session or the query. Keep personal data out of the page.
- Server Islands stream request-specific HTML, such as a visitor's cart. Wire
  them in `islands { … }`. Their `render` takes one `context::ServerIsland`,
  or `context::ServerIslandWithQuery` for an entry `with query(…)`.
- Client Islands add browser behavior with custom elements. For a cart, the
  server owns the items and prices. The browser can track whether the cart
  is open with `data-open`. Never trust a price or permission from the DOM.

## Writing a site

- Bind an HTML template (`src/pages/home.html`) to a Rust type with
  `hermet::template!`. Put its `load` in `src/pages/home.rs`. A page without
  values or Server Islands can use `hermet::html!("pages/terms.html")`.
- Register routes in `src/manifest.rs`. Use `.until_deploy()` or `.cache(…)`
  for request-time rendering and `.prerender()` for static generation.
- A page can be a closure. Name its kind on the path, and `ctx` needs no type:
  `Page::at(shared("/x"), |ctx| async move { … })`. The others are `bundled`,
  `per_member` and `per_member_bundled`. With languages, use `site.routes()`.
- A form's handler can be a closure: `Form::at("/x", |ctx, form| async move { … })`.
  With languages, use `routes.form("/x")`, or `|ctx: context::Form, form|` for a
  form that reads no language.
- `.markdown(…)` builds pages from Markdown. Raw HTML stops the build.
  Use the folder's `style.css` for CSS and `layout.html` for the page layout.
  The layout can have its own `<style>` and Client Island `<script>`.
- Put reusable Client Islands in `src/components/`, one `<script type="module">`
  per HTML file. Use `textContent` for text. Do not use `innerHTML`.
- Use `<style>` for scoped CSS and `src/global.css` for site-wide rules.
  Hermet renames scoped classes. Toggle `data-*` attributes from JS instead.
- Register forms and APIs with `.form(…)` and `.api(…)`. Form and POST API
  paths are fixed. Send IDs in the body.
- Configure Cloudflare in `cloudflare.rs`. Adding `wrangler.toml` stops the CLI.
  Let Hermet manage session keys. Do not set `HERMET_SESSION_KEY_*` yourself.

## Commands and references

- Run `hermet check` first. It checks the site without compiling it.
- Run `hermet check --full` before finishing. It also compiles the code.
- `hermet build` checks the site, builds the Worker and runs it to check routes.
- `hermet dev` builds and serves the site locally.
- Use `hermet update` to update Hermet dependencies in `Cargo.toml`.
  Do not edit Hermet dependency versions by hand.

Read [the guide](https://hermet.build/llms-full.txt) before adding features
such as login, cache purging, Queues, Durable Objects or WebSockets, or
deploying. If `hermet check` fails, follow its diagnostics. See the
[Hermet README](https://github.com/toshi-kuji/hermet) for the full rules.
