# Hermet

**SSR. Islands. Rust.**

Hermet is an SSR/Islands framework for Cloudflare Workers, written in Rust.

Hermet separates shared page HTML from visitor-specific content. A page can share one version across visitors or one per member type. The site chooses whether to cache it at the edge. The parts that differ per user are Server Islands, and the parts that run only in the browser are Client Islands. A page's Load receives the path parameters and read-only access to the site's shared data. On a page rendered once per member type, it also receives the member type. It has no access to the visitor's session. Hermet uses types, the manifest, and the delivery architecture to keep these parts separate. Which tables a Load reads is the site's code to decide.

> **Hermet is under active development.** Hermet depends directly on commits from two unmerged workers-rs pull requests ([#1078](https://github.com/cloudflare/workers-rs/pull/1078), [#1079](https://github.com/cloudflare/workers-rs/pull/1079)). The API will change. Only the `hermet` command is released on crates.io (`hermet-cli`, with `hermet-build`, `hermet-config` and `hermet-syntax`, from 0.2.1). The runtime is not: the crates named `hermet` and `hermet-macros` there are placeholders that hold the names and have no code, so a site depends on this repository at a tag, as `hermet new` writes. Before deploying to production, review the safeguards and limits described in this README against your site's requirements. To report a vulnerability, see [SECURITY.md](SECURITY.md).

## Contents

- [How it works](#how-it-works): the four roles (Gate, Shared Renderer, Server Islands, Client Islands), where your data belongs, where state lives (why most sites need no client-side store)
- [Design philosophy](#design-philosophy) and the questions we keep in mind
- [Getting started](#getting-started): prerequisites, creating a minimal site, choosing where HTML is rendered, optional features (`markdown`, `locales`), development workflow (with or without Wrangler), where each part of Hermet runs (Builder, Gate, Shared Renderer, Patcher), why `hermet-patch`
- [Writing a site](#writing-a-site): pages, writing a component, templates, CSS, static files, images at several widths, shared data, rendering and serving HTML, Islands, members-only pages, logging in with a code sent by email, pages, forms and APIs behind Cloudflare Access, languages of a site, forms and APIs, forms with a file, sending and receiving email, queues, Workers AI, Durable Objects, WebSocket routes (rooms), webhooks, APIs for programs, middleware, scheduled jobs, mistakes the build catches
- [Testing and deploying](#testing-and-deploying): tests, samples (an index from each feature to its code and to the check that shows it, and where that check runs), local vs. production, CLI, moving a site to a newer version (`hermet update`), notes for AI coding agents (`hermet agents`), `hermet deploy`, canonical URLs and `sitemap.xml`, Cloudflare Web Analytics, offline pages (a Service Worker), deployment settings
- [Repository layout](#repository-layout)
- [License](#license)
- Verification records and edge-case rules live in a separate document: [docs/verification.md](docs/verification.md)

## How it works

```
Browser
  │
  ▼
Gate (the Worker's default entrypoint; runs on every request handled by the Worker, in front of the cache)
  ├─ Authentication, members-only checks, forms and APIs
  ├─ Requests the page from the Shared Renderer entrypoint, path only ──▶ Workers Cache ──▶ Shared Renderer (does not run on a HIT)
  │                                                                                         └─ Renders the page's HTML, the same for everyone (SSR)
  └─ Streams that HTML, then streams each Server Island as the Gate renders it
```

### The four roles

| Role | What it does | Where it runs | In code |
|---|---|---|---|
| **Gate** | Authenticate and authorize requests. It also handles forms, APIs, webhooks and APIs for programs | The Worker's default entrypoint, on every request handled by the Worker, in front of the cache | `hermet::gate()` |
| **Shared Renderer** | Render shared HTML and cache it at the edge. The HTML is the same for everyone (or for everyone allowed in), layout and body together. It never receives the Request, cookies, or the user | The Worker's entrypoint named `SharedRenderer`, behind Workers Cache; it does not run on a cache hit | `hermet::shared_renderer()`. A page's Load reads the data of shared HTML: `context::Page`, `Shared` |
| **Server Islands** | Render and stream personalized content (cart contents, login state, and so on), as a continuation of the same response | The Gate, on each request | `context::ServerIsland` |
| **Client Islands** | Add JavaScript with custom elements (Declarative Shadow DOM or light DOM) | The browser | Custom elements, `data-*` |

A page is rendered on the server when it is requested (SSR), and the HTML that is the same for everyone is cached: on a cache miss, the Shared Renderer entrypoint renders the shared layout, the page body and the components factored out of it (`components/`) together, for that URL, and Workers Cache keeps the result. Islands add what cannot be shared: a Server Island is rendered per request by the Gate and streamed after the shared HTML; a Client Island carries client-side JS. An Island can do both. (In this README, "shell" means only an outer frame prerendered at build time, into which content is put when the page is served. Hermet does not have one yet.)

Because Hermet targets Cloudflare only, application code (the Gate) can sit in front of the cache. That makes a few things straightforward: redirecting logged-out visitors to the login page on the server, sharing one cached copy of a members-only page among all members, and delivering per-user content without a second request.

### Where does your data belong?

- **Shared HTML**: data everyone can share. Public content can be rendered once and shared across requests. Product descriptions, blog posts, navigation, public information.
- **Server Islands**: personal data and authoritative state. Server Islands render personalized content and stream it to the browser separately from the shared HTML. Logged-in user information, shopping cart contents, account balances, order status.
- **Client Islands**: local and ephemeral UI state. Client Islands can keep temporary UI state in `data-*` attributes on custom elements and use JavaScript for interaction. Selected tabs, expanded menus, unsaved quantity changes, temporary filters, loading states.

| The data | Where it goes | Where it is kept, and how the browser gets it |
|---|---|---|
| The same for everyone | Shared HTML | Shared data (`shared_d1`, `shared_kv`, `shared_r2`). The Shared Renderer renders it into HTML; Workers Cache shares it |
| Different for each person | Server Islands | Sessions and user data (the cart in `examples/shop` is a table of the shop's D1, next to the products). The Gate reads the session; a Server Island renders the HTML and streams it in the same response |
| Decided by the server, and it matters on each request | Server Islands | The site's data on the server, read on each request and not from the cached HTML. It arrives in the same way |
| Secondary display state | Client Islands, in `data-*` | The element's attributes: `data-*`, and the ones HTML has for it (`hidden`, `disabled`, `aria-*`). It stays on that page and is not carried to another |
| State of an interaction in progress (ephemeral) | Client Islands, in `data-*` | The attributes, or the Client Island's own variables. Typed input stays in the form's own fields, and is sent when the visitor submits the form |

A page can also have one shared version per member type (`.only_for(…)` with `context::MemberPage`): that version is shared HTML too, for everyone of that type.

A `data-*` attribute of a Client Island can be changed in the browser. Always check a value that a decision rests on (a price, a permission, a balance) on the server.

### Where state lives

What a Hermet site usually does without is a client-side store: application state kept in the browser and kept in sync with the server (Redux, Zustand, React Context, a client-side fetch cache). Hermet puts together what each page needs on the server, on every request.

The result of a form lives on the server too: the handler checks the input, changes the data, and purges the cached shared HTML the change affects. The browser gets a 303 to the next page, which is rendered from the data as it is now. For an input the handler did not accept (nothing changed), it gets the page again with the input and the reasons, 422.

Why that is enough:

- **Pages are usually loaded from the server.** A new page gets its own HTML, so the browser usually has little application state to carry over.
- **The server holds the application's data.** A form that changed the data answers with a 303 (Post/Redirect/Get), so there is no browser copy to patch afterwards. (A form that changed nothing because it did not accept the input may answer with the page instead: `Reject::Invalid`, [Forms, APIs, and cache purge](#forms-apis-and-cache-purge).) If the change affects cached shared HTML, the handler purges it; if the purge is rate-limited, that HTML stays until its TTL. Server Islands read the data when they render each response.
- **Per-user parts are rendered on the server.** A cached page is personalized by its Server Islands, not by fetching user data in the browser and keeping it in state.
- **When a Client Island updates without reloading, the value comes from the server's response.** "Add to cart" in `examples/shop` calls the API, announces the returned count with a DOM event (`cart:changed`), and each Island that shows the count updates itself. Nothing keeps the count in the browser.

`examples/min-form` shows the split: the fields hold what was typed, `x-contact-form` keeps only whether it is editing, reviewing or sending, and the 303 to `/thanks` is how the server says the message was received.

What is still the browser's:

- **A page shown again from the browser's history is a snapshot, not a new response.** With the back-forward cache, Back can show the page as it was left, Server Island HTML included (Chromium did so for min-form's `/`, served with `Cache-Control: private, no-store`). A statically generated page can come back this way in Chrome, Firefox and Safari. A Client Island whose state must not come back as it was (min-form's "sending") resets it on `pageshow` when `event.persisted` is true. That event does not say whether a submission succeeded; only the server knows.
- **State kept across pages in the browser brings syncing back.** A "sent" flag in `sessionStorage`, for example, has to be kept in line with what the server actually did, by the site. Consider a session (read by the Gate) or a hidden form field first.
- **Some screens do need client-side state**: offline use, real-time co-editing, a large editor that works with a lot of data without page loads. Hermet has no store for them; that state lives inside the Client Island.

## Design philosophy

We want the code to be easy to follow, whether a person or an AI agent wrote it. That's why we put each page's caching choice next to its route. To keep a visitor's cart out of the shared cache, we render it separately in a Server Island.

We try to catch mistakes early, while the change is still fresh in our minds. We build on HTML forms and links, so the server can keep track of changes without a second copy of the data in the browser. When we add a feature, we also consider what it costs a small site that leaves it off.

The guide explains [why we made these choices](https://hermet.build/guide/philosophy) and [what we ask ourselves when considering a change](https://hermet.build/guide/philosophy#proposing-a-change).

## Getting started

### Prerequisites

Needed for either development workflow (see [Development workflow](#development-workflow-with-or-without-wrangler) below):

- Rust (stable, 1.91 or later) with the `wasm32-unknown-unknown` target
- The `hermet` command, installed with Cargo (one line, below)
- A network connection for the first run, which takes a few minutes: the first command that builds (`hermet build`, `hermet dev`, `hermet deploy`) installs the worker-build Hermet is verified with (1–2 minutes, once), and the first site build takes about a minute (57 seconds for a site made with `hermet new`, on Linux with 4 cores, without the time for downloads; it also downloads wasm-bindgen and wasm-opt)

To run a site locally, `hermet dev` needs nothing more: it downloads the pinned workerd (Cloudflare's Workers runtime, one executable; about 45 MB, once, checked by SHA-256) and unpacks it with the system's `tar`.

Needed only if you choose `wrangler dev` for the local run (workflow C; `hermet dev` serves every sample without them). Building, static generation included, and deploying do not use them:

- Node.js 22.19 or later (required by Wrangler 4.177.0; tested with v26) and Wrangler 4.177.0 (run it with `npx wrangler@4.177.0`; no sample has a `package.json` any more)

```sh
rustup target add wasm32-unknown-unknown
cargo install hermet-cli --version 0.15.0 --locked   # installs hermet
```

(Working in a clone of this repository instead: `cargo install --path crates/hermet-cli`, from its root.)

**With an AI coding agent.** Hermet is new, and an agent can fall back on the conventions of the frameworks it knows. Give it the guide first, so that it writes routes in the manifest and the configuration in `cloudflare.rs`. The website serves the guide in two files made for that:

- `https://hermet.build/llms-full.txt` is the whole getting-started guide as one Markdown file;
- `https://hermet.build/llms.txt` is its index, one line per chapter, with links to this README and the samples.

Both are made from the same guide that hermet.build publishes, when the website is built.

A site made by `hermet new` carries notes for agents in `AGENTS.md`, a file an agent reads by itself: the rules that differ from other frameworks, the commands, and when to read the guide above. Nothing has to be handed over by hand there. A site that exists already gets the same notes with `hermet agents` (see [Notes for AI coding agents](#notes-for-ai-coding-agents-hermet-agents)).

**worker-build is installed for you.** A site's build runs `worker-build`, and the one Hermet needs is not a release yet: it is a commit of workers-rs (pull request #1079, which includes #1078). The worker-build of crates.io (`cargo install worker-build`) has the same version number, 0.9.0, but does not emit the Shared Renderer entrypoint. So `hermet` keeps its own: the first `hermet build`, `hermet dev` or `hermet deploy` installs that commit with Cargo under the cache folder (`$XDG_CACHE_HOME` or `~/.cache`, then `hermet/worker-build/<commit>/`; `%LOCALAPPDATA%` on Windows) and runs it from there. A worker-build on your `PATH` that is that same commit is used instead (nothing is installed); one that is not (the crates.io one, say) is passed over. `hermet check --deploy` installs nothing: before the first build it says, as a warning, that the build will. A build command in `cloudflare.rs` that names a path to a worker-build is run as written and checked as before (its version, and where it was installed from; a warning when that cannot be told). `hermet deploy --no-build` builds nothing, so it does not look at worker-build.

### Create a minimal site

```sh
# Run it anywhere. The new site depends on Hermet at the tag of your hermet (with a clone of this repository instead:
# hermet new my-site --hermet-path <path to the clone>)
hermet new my-site
cd my-site
hermet check                # checks configuration, templates, CSS, and Client Island JS (the site's own code is not compiled; the first run downloads dependencies)
hermet build                # builds the Worker (worker-build) without a Cloudflare token; about a minute the first time
hermet dev                  # builds and serves it at http://127.0.0.1:8787 with workerd (no Node.js, no Wrangler); Ctrl-C stops it
```

This creates the smallest site that runs (14 files), with no login and no database: one page at `/` that says "Hello, Hermet!", in a shared layout with a little CSS. It is where a site of your own starts: the page names the file to change first, `src/pages/home.html`. It has none of the other parts a site can have (a second page, a component, a Client Island, a Server Island, a form, Markdown), no JavaScript, and no feature of the `hermet` crate turned on. Those are shown by the [templates](#templates-hermet-new---template) and the [samples](#samples), and each is added to this site as [Writing a site](#writing-a-site) says. `hermet build` writes the Worker to `build/`, the page to `.hermet/public/`, a build record to `.hermet/build-record.json`, and the file `wrangler dev` reads to `.hermet/wrangler/default.json`. To deploy it, or for the other ways to run it, continue with [Development workflow](#development-workflow-with-or-without-wrangler).

| File | Contents |
|---|---|
| `Cargo.toml`, `build.rs` | `crate-type = ["cdylib"]`, the render program (`[[bin]]`, `[package.metadata.hermet.prerender]`); depends on `hermet` and `worker`, with `hermet-build` and `hermet-config` as build dependencies. `build.rs` takes `cloudflare.rs` in and calls `hermet_build::run_site` |
| `cloudflare.rs` | The Cloudflare configuration, in Rust. Shown below |
| `src/lib.rs` | The Gate and Shared Renderer entrypoints (the same as the first example in [Writing a site](#writing-a-site)), and the folders of Rust files (`pub mod components;`, `pub mod manifest;`, `pub mod pages;`: public, because the render program uses the manifest) |
| `src/manifest.rs` | The manifest, with one page: `/`, put into the layout with its title (`.layout(layout("my-site"))`) and rendered at build time (`.prerender()`). Its comments say what to write for a page the Worker renders on request, and where the next page, form or API goes |
| `src/bin/render.rs` | The render program: `hermet build` runs it to write the pages rendered at build time. It reads `src/lib.rs` as a module, and its last line is the program |
| `src/pages/` | The page: Rust (`home.rs`: the type `HomeView`, with one field, and `load`, which makes it) and HTML (`home.html`, a fragment, with `{name}` where the field goes), and `mod.rs`, which lists the pages' Rust files |
| `src/components/` | What pages share: `layout.html`, the shared layout (the document), and `mod.rs`, with the layout's type and the function that puts a page into it |
| `src/global.css` | The CSS of the whole site: the look of the first page, in light and in dark |
| `.gitignore` | `target/`, `build/`, `.hermet/`, and so on |
| `AGENTS.md` | Notes for AI coding agents that work on the site: what `hermet agents` prints. Remove the file if you do not want it |

```rust
// cloudflare.rs as written by hermet new (its header comment left out). compatibility_date must be 2025-11-17 or later (ctx.exports)
use hermet_config::*;

pub fn site() -> Site {
    // One function per mode. `default` is the one used when no `--mode` is given. To add another (a development Worker
    // with its own name and storage, say): `Site::new(default).mode("dev", dev)`, then `hermet deploy --mode dev`
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    // Build::prerender(): the pages the manifest declares with `.prerender()` are rendered at build time.
    // The other pages are rendered by the Worker on request
    Ok(Config::new().build(Build::prerender()).worker(Worker::new("my-site").compatibility_date("2026-11-13")))
}
```

Hermet reads the site's Cloudflare configuration from `cloudflare.rs` and from nothing else: it does not read `wrangler.toml`, `wrangler.json` or `wrangler.jsonc`, and every `hermet` command stops before anything else when one of them is next to `cloudflare.rs` (`config.wrangler_file`) or when there is no `cloudflare.rs` (`config.missing`). The cache settings for the Gate and the Shared Renderer entrypoint, `main`, and the public directory (once you add a Client Island or files under `static/`) are not written in `cloudflare.rs`: Hermet adds them. For `wrangler dev`, the build writes a configuration Wrangler reads (`.hermet/wrangler/<mode>.json`; see [Development workflow](#development-workflow-with-or-without-wrangler)).

- `hermet new` writes the site's dependencies on Hermet as this repository's git URL at the tag of the `hermet` that ran (`v<version>`; see `hermet --version`), so the site builds with the same version of Hermet as the command (to move the site to a later version, see [Moving a site to a newer version](#moving-a-site-to-a-newer-version-hermet-update)). Working in a clone of this repository instead, pass it with `--hermet-path <path to the clone>`: the dependencies are then written as paths into that checkout. A clone can be ahead of the last release: the tag of its version may not exist yet, or may be an earlier Hermet than the files the command writes (between a change to the settings and the release that carries it, the `cloudflare.rs` it writes does not compile against that tag). Without the flag the new site would name that tag.
- **The first change.** With `hermet dev` running, open `src/pages/home.html`, change the heading, and save. `hermet dev` names the file and builds again, and the page in the browser loads again with the new text. The `{name}` in the heading is a field: its value, `"Hermet"`, is in `src/pages/home.rs`. The guide goes on from here: [Your first site](https://hermet.build/guide/first).
- **In a folder that exists: `hermet new .`** The project is written in the current folder, which gives it its name, with the same files as in a new folder of that name. The steps the command prints then start with `hermet check`, without a `cd`.

  ```sh
  mkdir my-site
  cd my-site
  git init
  hermet new .
  hermet dev
  ```

  - What the folder holds is left as it is: `.git/`, a README, any file the project does not write.
  - No file is written over, and nothing is merged. The command looks at every path it writes before it writes the first one. When one is taken, it names each of them and writes nothing: a file that is there (`.gitignore`, `Cargo.toml`), a file where the project has a folder (`src`), or a symbolic link at one of the paths or above it, which would send a file out of the folder. Move them away and run it again. Running `hermet new .` a second time in the project stops the same way, with your files as they are.
  - The folder's name has to pass the rules of a project name, below. When it does not, rename the folder, or make the project in a new one (`hermet new my-site`).
  - `hermet new my-site` still wants a name that is free: when `my-site` exists, it stops and names `hermet new .`. The command makes that folder itself, so a folder of that name that appears while it runs is not written into.
  - Choose a folder whose contents and parent you trust. Both forms of `hermet new` keep the project folder open while writing. If a write fails after the initial check (for example, because the disk is full or a symbolic link appeared on a project file's path), the command stops. It names the files it has already written and leaves them in place.
  - If writing a file stops partway through, the message also names that file. It can be empty or hold part of its text.
- The project name (`my-site`) becomes the name of the Worker and of the site's Rust crate. It starts with a lowercase letter, has only lowercase letters, digits and `-`, does not end with `-`, and is at most 63 characters. `hermet new` also refuses a word of the Rust language (`match`, `type`) and the name of a crate the site uses (`hermet`, `worker`, `std`): the site's code would not compile. The Worker can still have such a name: it is `Worker::new(…)` in `cloudflare.rs`, which you can change after the site is made.
- To see the site in a browser, run `hermet dev` (workflow B), or continue with workflow A (deploy to a development Worker) or C (run `wrangler dev` locally) under [Development workflow](#development-workflow-with-or-without-wrangler). Both work with this same `my-site`.
- To add pages and forms, see [Writing a site](#writing-a-site). To render HTML at build time, see the next table.

#### Templates (`hermet new --template`)

```sh
hermet new my-docs --template docs   # a new folder my-docs, started from the template docs
hermet new . --template docs         # the same in the current folder
hermet new --help                    # the templates, with what each one has
```

A template is another set of files to start from, in place of the minimal site above. It is written once: nothing in the project records which template it came from, and afterwards it is a Hermet site like any other, changed, updated (`hermet update`) and deployed the same way. A feature a template does not have is added to it as to the minimal site.

`blog` and `docs` are sites to start from. `i18n` and `todo` are small examples of one feature each, to read in one sitting and to change: a site in two languages, and a Client Island. Each runs locally as it is made, without an account or a database.

| Template | What the project has |
|---|---|
| `blog` | An HTML home page, and a blog of Markdown posts at `/blog/`: the `.md` files of `content/blog/`, in a page of the site's own. [Below](#the-blog-template-a-home-page-and-a-blog-of-markdown-posts) |
| `docs` | A documentation site of Markdown pages: the `.md` files of `content/`, served at `/`, in Hermet's standard layout. [Below](#the-docs-template-a-site-of-markdown-pages) |
| `i18n` | A site in English and Japanese: the `.md` files of `content/en/` and `content/ja/`, at `/…` and `/ja/…`, in a page with its words in each language. [Below](#the-i18n-template-a-site-in-english-and-japanese) |
| `todo` | One page with a list of tasks, a Client Island: add a task and mark it done, in the browser's memory. [Below](#the-todo-template-a-page-with-a-list-of-tasks) |

- A name that is not in the list stops the command before anything is written, and the message has the names there are.
- A project starts from one template: `--template` given twice is refused.

#### The `blog` template: a home page and a blog of Markdown posts

```sh
hermet new my-blog --template blog
cd my-blog
hermet dev                  # the home page at http://127.0.0.1:8787, and the blog at /blog/
```

With `--template blog`, the new site is the minimal site with a blog beside its home page: the posts are the `.md` files of the folder `content/blog/`, and a page function of the site's own puts each one into the site's HTML ([Pages from a folder of Markdown](#rendering-and-serving-html)). `hermet check --full` and `hermet build` pass on it as it is made. It has the 14 files of the minimal site and 6 more:

| File | Contents |
|---|---|
| `content/blog/index.md` | The first page of the blog, at `/blog/`: a list of links to the posts, written by hand |
| `content/blog/first-post.md`, `content/blog/second-post.md` | Two short posts, at `/blog/first-post/` and `/blog/second-post/`. `order` at the top of each file places it |
| `src/pages/post.rs` | The page function (`page`): it gives the title, the converted Markdown and the links to the pages before and after to `post.html`. The words of the links ("Previous", "Next") are here |
| `src/pages/post.html` | The HTML of a page of the blog: a whole document, with a skip link, `<header>` navigation to the home page and the blog, `<main>` for the post, and a `<style>` of its own |
| `src/pages/post_link.html` | One link to the page before or after |

Four files of the minimal site differ: `Cargo.toml` has `features = ["markdown"]` on the `hermet` dependency, `src/manifest.rs` has the line `.markdown(hermet::markdown!("content/blog").at("/blog/"), post::page)`, `src/pages/mod.rs` names `post`, and `src/pages/home.html` links to `/blog/`.

- **To add a post**, make a file in `content/blog/` with a `title` and an `order`, and add it to the list in `content/blog/index.md`. The links to the pages before and after follow the files.
- **To change the words of the links**, change `"Next"` to `"Next article"` in `src/pages/post.rs`: every page of the blog follows.
- **To change the look**, change `src/pages/post.html` and its `<style>`, or `src/global.css` for the whole site.
- **To add a blog to a site you have already**, add the same things by hand: the guide has the steps ([Add a blog to a site](https://hermet.build/guide/static#add-a-blog-to-a-site)).

#### The `docs` template: a site of Markdown pages

```sh
hermet new my-docs --template docs
cd my-docs
hermet dev                  # the first page, at http://127.0.0.1:8787, is content/index.md
```

With `--template docs`, the new site is a documentation site to write in Markdown: its pages are the `.md` files of the folder `content/`, served at `/`, in Hermet's standard layout with its standard CSS ([Pages from a folder of Markdown](#rendering-and-serving-html)). You write Markdown to start, and no Rust. `hermet check --full` and `hermet build` pass on the site as it is made.

| File | Contents |
|---|---|
| `content/index.md` | The first page of the site, at `/`, with the project's name as its title |
| `content/about.md` | The second page, at `/about/`: how to add a page, and what to add to change the look (`content/style.css`), the HTML around the content (`content/layout.html`) and what a page is made of (a page function in Rust). The new site is its own first lesson |
| `src/manifest.rs` | One line: `.markdown(hermet::markdown!("content").at("/"), hermet::markdown::page)` |
| `src/lib.rs`, `src/bin/render.rs` | The Gate and Shared Renderer entrypoints, and the render program, as in the minimal site |
| `Cargo.toml`, `build.rs`, `cloudflare.rs`, `.gitignore` | As in the minimal site, with `features = ["markdown"]` on the `hermet` dependency |
| `AGENTS.md` | The notes for AI coding agents of every site, and after them what is true of this one: where its pages come from and where they are served |

- **The folder holds Markdown alone** (10 files in the site, two of them in `content/`). There is no `style.css` and no `layout.html`: the pages have the standard look until you add one of the two files, and a newer Hermet can improve that look.
- **The site has no page of its own**: no template, no component, no page function, and none of the folders the minimal site has for them (`src/pages/`, `src/components/`). The navigation and the links to the pages before and after are made from the files.
- **It is a Hermet site like any other.** A page the Worker renders, a form, an API or a login is added in `src/manifest.rs` later, as in [Writing a site](#writing-a-site).
- **A site with pages of its own and pages from Markdown** starts from the minimal site (`hermet new` without `--template`), which has the render program already. Add three things to it: `features = ["markdown"]` on the `hermet` dependency in `Cargo.toml` (`hermet = { git = "…", tag = "…", features = ["markdown"] }`), a line in the manifest (`.markdown(hermet::markdown!("content").at("/docs/"), hermet::markdown::page)`, at a path no other page has), and the folder with a first file (`content/index.md`).
- `hermet update` moves a site made from the template as any other: the tag changes, and the feature stays.

#### The `i18n` template: a site in English and Japanese

```sh
hermet new my-guide --template i18n
cd my-guide
hermet dev                  # the English pages at http://127.0.0.1:8787, and the Japanese ones at /ja/
```

With `--template i18n`, the new site is in two languages ([Serving a site in its languages](#serving-a-site-in-its-languages)): English is the default language and has no prefix, and Japanese is at `/ja/…`. Its pages are one folder of Markdown with a folder for each language, in a page of the site's own. `hermet check --full` and `hermet build` pass on it as it is made (21 files).

| File | URL | Contents |
|---|---|---|
| `content/en/index.md`, `content/ja/index.md` | `/`, `/ja/` | The first page, in each language |
| `content/en/two-languages.md`, `content/ja/two-languages.md` | `/two-languages/`, `/ja/two-languages/` | An article in both languages: the file at the same path in the other folder is its translation |
| `content/en/translate.md` | `/translate/` | An article in English only. `/ja/translate/` is a 404, and `hermet build` writes a warning that names the file and the language it is missing in |

| File | Contents |
|---|---|
| `src/lang.rs` | The languages (`enum Lang`, with `hermet::Locale`), and the words of the site's own HTML in each: the name of each language, the skip link ("Skip to main content" and "本文へスキップ"), the names of the lists for a screen reader, "Next article" and "次の記事". Each word is a `match` that names both languages, with no `_` arm |
| `src/manifest.rs` | `App<Lang>`, `.locales()`, and the folder: `.markdown(hermet::markdown!("content").at("/"), article::page)` |
| `src/pages/article.rs` | The page function. It takes `&MarkdownPage<Lang>`: `page.locale()` is the page's language, `page.pages()`, `page.previous()` and `page.next()` are the pages of that language, and `page.url_in(other)` is the same page in another language, or `None` |
| `src/pages/article.html` | The HTML of a page: a whole document with `<html lang="{hermet:lang}" dir="{hermet:dir}">`, a skip link, `<header>` with the list of pages and the link to the other language, `<main>` with the article and the links to the articles before and after, and a `<style>` of its own |
| `src/pages/article_link.html`, `src/pages/article_current.html`, `src/pages/article_language.html` | One link to a page of the same language, one for the current page (with `aria-current="page"`), and one to the same page in another language (with `lang` and `hreflang`) |

The rest is what every site has, with `features = ["markdown", "locales"]` on the `hermet` dependency and the CSS of the minimal site (`src/global.css`).

- **Compare a page in its two languages**: `/two-languages/` and `/ja/two-languages/`. `<html lang>`, the names of the lists, the words of the links and the text differ, and each links to the other.
- **To change a word**, change it in `src/lang.rs`: `"次の記事：{title}"` to `"次へ：{title}"`. After the rebuild, open `/ja/` to see `次へ` on the link to the next article. The English home page still says `Next article`.
- **To translate the article**, copy `content/en/translate.md` to `content/ja/translate.md` and write it in Japanese. At the next build the warning is gone, `/ja/translate/` is a page, the Japanese pages list it, and the two pages link to each other. A link to the other language is written only where the page is in that language.
- **English and Japanese are this example's choice.** For other languages, change the variants of `Lang`, give each `match` its words (a language without words does not compile), and name the folders of `content/` after the languages' tags. Hermet does not translate: the text of each language is yours.
- The links are made at build time, and the Worker keeps nothing of them. The guide compares the same article on a site without languages, in Japanese only, and in both ([One article, three ways](https://hermet.build/guide/languages#one-article-three-ways)).

#### The `todo` template: a page with a list of tasks

```sh
hermet new my-list --template todo
cd my-list
hermet dev                  # the list at http://127.0.0.1:8787
```

With `--template todo`, the new site is the minimal site with a list of tasks on its page: a [Client Island](#client-islands), which runs in the browser. Type a task and add it, and tick it when it is done. The list is kept in the page's memory: nothing is sent to the Worker, the site has no database, and reloading the page clears the list (the page says so). `hermet check --full` and `hermet build` pass on it as it is made. It has the 14 files of the minimal site and one more:

| File | Contents |
|---|---|
| `src/components/todo.html` | The list, in one file: its HTML (the element `<x-todo>` with a form, an empty list and the `<template>` of a task), its CSS, and one `<script type="module">` that defines the element |

Three files of the minimal site differ: `src/components/mod.rs` has the type of the component (`TodoList`, with no field), and `src/pages/home.rs` and `src/pages/home.html` put it into the page (`Markup::of(&TodoList {})`, `{todo}`).

- **Adding a task** copies the `<template>` and writes what was typed with `textContent`, as text. The script builds no HTML from a string.
- **Nothing is sent before the script runs.** The field and the button are `disabled` in the HTML, and the script enables them once it listens to the form. A form without that would send the task to the Worker in the URL (`/?task=…`) while the script is still loading, or with JavaScript turned off.
- **Marking a task done** is its checkbox, and the CSS of the component strikes a checked task through: `.todo :checked + .task`. To change how a task that is done looks, change that rule. A long task without a space is wrapped (`overflow-wrap: anywhere`).
- **To change what the list does** (remove a task, count the ones left), change the `<script>` of the same file. `hermet build` writes it to a public file that the page loads by hash.
- **To keep the list**, it has to be stored somewhere: the browser's storage, from the same script, or a database, through a form or an API of the site ([Forms, APIs, and cache purge](#forms-apis-and-cache-purge)). The template stores nothing.

#### The settings, and how they follow Cloudflare's `cloudflare.config.ts`

`cloudflare.rs` is written in the shape of Cloudflare's own programmatic configuration (`cloudflare.config.ts` of the Cloudflare CLI), as far as Rust allows: the same settings, in the same places, under the same names in Rust's spelling. Someone who has read Cloudflare's documentation finds each setting where it says, and a setting Hermet adds later has its place already. What is sent to Cloudflare is the same either way.

| | `cloudflare.config.ts` | `cloudflare.rs` |
| --- | --- | --- |
| The Worker | `worker: { name, compatibilityDate, compatibilityFlags }` | `Worker::new(name).compatibility_date(…).compatibility_flags([…])` |
| What the code reaches (`env.NAME`) | `env: { DB: bindings.d1({ id, name }) }` | `.env(DB, bindings::d1().id(…).name(…))` |
| | `bindings.kv({ id })`, `bindings.r2({ name, jurisdiction })` | `bindings::kv().id(…)`, `bindings::r2().name(…).jurisdiction(…)` |
| | `bindings.sendEmail(…)` | `bindings::send_email()`, restricted with `.destination_address(…)`, `.allowed_destination_addresses([…])`, `.allowed_sender_addresses([…])` (the keys of Wrangler's `[[send_email]]`) |
| | `bindings.rateLimit({ namespace, simple: { limit, period } })` | `bindings::rate_limit().namespace(…).simple(limit, period)` |
| | `bindings.queue({ name })` | `bindings::queue().name(…)` |
| | `bindings.ai()` | `bindings::ai()` |
| | `bindings.images()` | `bindings::images()` |
| | `bindings.durableObject({ worker, exportName })` | `bindings::durable_object().export_name(…)` |
| | `bindings.text("…")`, `bindings.json(…)`, `bindings.assets()` | `bindings::text("…")`, `bindings::json(…)`, `bindings::assets()` |
| What starts it | `triggers: [triggers.scheduled({ schedule: "0 * * * *" })]` | `.triggers([triggers::scheduled("0 * * * *")])` |
| | `triggers.queue({ name, maxBatchSize, maxBatchTimeout, maxRetries, deadLetterQueue, maxConcurrency, retryDelay })` | `triggers::queue(NOTIFY).name(…).max_batch_size(…).max_batch_timeout(…).max_retries(…).dead_letter_queue(…).max_concurrency(…).retry_delay(…)`; `triggers::queue_detached(…)` to stop receiving from a queue |
| What the Worker exports | `exports: { Counter: exports.durableObject({ storage: "sqlite" }) }` | `.exports([exports::durable_object("Counter").storage("sqlite")])`; `.renamed_to(…)` and `.deleted()` for a class that was renamed or removed |
| | `triggers.fetch({ pattern: "example.com/api/*" })` | `triggers::fetch("example.com/api/*")`; `triggers::fetch_detached("example.com/old-api/*")` takes the Worker off a route (Hermet's own) ([a path of an existing host](#a-path-of-an-existing-host)) |
| Where it is published | `domains: ["example.com"]`, `workersDev`, `previewUrls` | `.domains(["example.com"])`, `.workers_dev(…)`, `.preview_urls(…)`; `.preview_domain("preview.example.com")` for a domain that serves Previews alone, and `.preview_domain_detached(…)` to take it off (Hermet's own) ([a domain for Previews](#a-domain-for-previews)) |
| | (the other site routes a path to it) | `Config::base_path("/blog")` beside `.worker(…)`, for a whole site under a path (Hermet's own) ([a whole site under a path](#a-whole-site-under-a-path-base_path)) |
| Public files | `assets: { htmlHandling, notFoundHandling }` | `.assets(Assets::new().html_handling(…).not_found_handling(…))` |
| Observability | `observability: { … }` | `.observability(Json::obj([…]))`, in Wrangler's key names |
| The CPU limit | `limits: { cpuMs }` | `.cpu_ms(50)`; `.cpu_ms_default()` goes back to Cloudflare's default (Hermet's own) ([the CPU limit](#the-cpu-limit)) |
| What Previews use instead | (`previews` in Wrangler's configuration file) | `Site::new(default).preview(preview)`, with `Preview::new().env(DB, …)` ([storage for Previews](#storage-for-previews)) |
| The account | `accountId` beside `worker` | `Config::account_id(…)` beside `.worker(…)` |

```rust
pub const DB: D1 = D1::binding("DB");
pub const SESSIONS: Kv = Kv::binding("SESSIONS");

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(
        Worker::new("my-site")
            .compatibility_date("2026-11-13")
            .env(DB, bindings::d1().id("…").name("my-site-db"))
            .env(SESSIONS, bindings::kv().id("…"))
            .env("GREETING", bindings::text("hi"))
            .triggers([triggers::scheduled("0 * * * *")])
            .domains(["example.com"]),
    ))
}
```

Where it differs, and why:

- **Storage, the email binding, the Workers AI binding, the Images binding and a Durable Object binding are named by a typed constant** (`DB`, `SESSIONS`, `MAIL: Email`, `AI: Ai`, `IMAGES: Images`, `COUNTER: DurableObject`), and the constant's type decides which binding fits: `.env(DB, bindings::kv())` does not compile. Cloudflare generates TypeScript types from the configuration for the same purpose. A value or the assets binding takes a plain name (`"GREETING"`).
- **A queue the site receives from has a name of the site's own** (`triggers::queue(NOTIFY)`, with `pub const NOTIFY: Consumer = Consumer::named("NOTIFY");`), where Cloudflare's trigger has the queue's name alone. The manifest registers the handler under that constant, which is the same in every mode while the queue's name may differ per mode. See [Queues](#queues-background-jobs-and-retries).
- **Two queue settings of Cloudflare's configuration are not in `cloudflare.rs`, because neither does anything for a Hermet site.** `visibilityTimeoutMs` of `triggers.queue` is a setting of a pull consumer, which reads a queue over HTTP from outside Workers; a Hermet site's consumer is its Worker, and Wrangler does not send the setting for a Worker consumer either. `deliveryDelay` of `bindings.queue` has no effect: Wrangler 4.172.1 warns that it is deprecated, and the wait before a first delivery is a setting of the queue itself. See [Queues](#queues-background-jobs-and-retries).
- **A queue the Worker stops receiving from is named** (`triggers::queue_detached("my-site-jobs")`). `hermet deploy` removes the Worker as a queue's consumer only where `cloudflare.rs` says so: the Worker's name on a consumer does not say who attached it. A queue the Worker receives from that the file names in neither way stops the deploy before anything is sent. See [Queues](#queues-background-jobs-and-retries).
- **`bindings::ai()` has no `dev: { remote }`.** With Cloudflare's tools, a local call to Workers AI reaches the real model and is billed. `hermet dev` calls no model; the site supplies the answers. See [Workers AI](#workers-ai-calling-a-model). `bindings::images()` has none either: `hermet dev` resizes nothing and answers with the original. See [Images at several widths](#images-at-several-widths-app-images).
- **`exports` holds the site's Durable Object classes and nothing else.** Cloudflare's `exports` also has the Worker's entry points; Hermet writes those itself (the Gate and the Shared Renderer, with their cache settings), so the names `default` and `SharedRenderer` are refused there. Cloudflare's `bindings.durableObject({ worker, exportName })` names another Worker. For the Worker's own classes, Cloudflare recommends `ctx.exports`. Hermet binds only the site's own classes, so `bindings::durable_object()` has no `worker` setting. Transfers between Workers are not supported. See [Durable Objects](#durable-objects-state-in-one-place).
- **Modes are registered functions** (`Site::new(default).mode("dev", dev)`), where Cloudflare passes `mode` to one function. A mode that is not registered is refused before any function runs, and choosing `dev` reads none of `default`'s environment variables.
- **The build is in the same file** (`Config::build`); Cloudflare does not keep it in `cloudflare.config.ts`: a Vite project sets it in its Vite configuration, and for a project that the Cloudflare CLI (`cf`) builds with Wrangler, `cf` generates a `wrangler.config.ts`. **`Config::web_analytics`**, **`Config::public_origin`** (canonical URLs and `sitemap.xml`), **`Config::service_worker`** ([offline pages](#offline-pages-a-service-worker)), and **`Worker::websockets`** and **`Worker::revocation_record`** ([WebSocket routes](#websocket-routes-rooms)) are Hermet's own.
- An ID is required where Cloudflare can create the storage for you: `hermet deploy` does not create storage, and it does not create queues. A Durable Object class is the exception: Cloudflare creates it from the declaration, at the deploy.
- Only the settings above exist. Cloudflare's other bindings and triggers are not in Hermet. Sending and receiving email are: see [Sending email](#sending-email) and [Receiving email](#receiving-email). Rate Limiting is: see [Limiting requests](#limiting-requests). Queues are: see [Queues](#queues-background-jobs-and-retries). Workers AI is: see [Workers AI](#workers-ai-calling-a-model). Resizing images is: see [Images at several widths](#images-at-several-widths-app-images). Durable Objects are: see [Durable Objects](#durable-objects-state-in-one-place).

`bindings` here is the module of `hermet-config` that `cloudflare.rs` gets from `use hermet_config::*;` (`bindings::d1()` and the others). It is not the `bindings` module of the site's own library, which holds the typed constants that `hermet::bindings!()` generates from this file. A `cloudflare.rs` that declares a `bindings` module of its own writes `hermet_config::bindings::d1()`.

Until 0.2.1 the settings had Wrangler's names. To move a `cloudflare.rs`:

| 0.2.1 and before | Now |
| --- | --- |
| `Config::new().compatibility_date(d)`, `.compatibility_flags(f)` | `Worker::new(name).compatibility_date(d)`, `.compatibility_flags(f)` |
| `Config::observability(j)`, `Config::assets(a)` | `Worker::observability(j)`, `Worker::assets(a)` |
| `.d1(DB, D1Db::id(i).name(n))` | `.env(DB, bindings::d1().id(i).name(n))` |
| `.kv(KV, KvNs::id(i))` | `.env(KV, bindings::kv().id(i))` |
| `.r2(R2, R2Bucket::name(n).jurisdiction(j))` | `.env(R2, bindings::r2().name(n).jurisdiction(j))` |
| `.var("NAME", text)`, `.var_json("NAME", json)` | `.env("NAME", bindings::text(text))`, `.env("NAME", bindings::json(json))` |
| `Assets::new().binding("ASSETS")` | `.env("ASSETS", bindings::assets())` |
| `.crons(["0 * * * *"])` | `.triggers([triggers::scheduled("0 * * * *")])` |

### Choose where HTML is rendered

You choose when and where HTML is rendered for each page. Static generation is a per-page setting, so it can coexist with pages rendered on request in the same site (`examples/status` mixes the two). For details, see [Rendering and serving HTML](#rendering-and-serving-html).

| | Rendered on request (the usual case) | Static generation: render program in the site's package | Static generation: render program in a package of its own |
|---|---|---|---|
| How to write it | `Page::at(…).cache(…)` or `.until_deploy()` | `Page::at(…).prerender()`, or `.prerender_each(paths)` for a path with a `{param}`, or `App::markdown(…)` for a folder of Markdown, in the manifest, `Build::prerender()` in `cloudflare.rs`, a `[[bin]]` of the site whose program is one line (`hermet::render_main!`), `native = "<the site's package>"` in Cargo.toml | `Build::prerender()` in `cloudflare.rs`, `native = "<render package>"` in Cargo.toml |
| When HTML is rendered | On request (by the Shared Renderer entrypoint; the result goes into Workers Cache) | At build time (by the program, on the build machine) | At build time (by the program, on the build machine) |
| Served by | The Worker | Static Assets (the Worker does not run) | Static Assets (the Worker does not run) |
| Server Islands, members-only pages (`only_for`), `cloudflare_access`, `redirect_with` | Supported | Not supported | Not supported |
| Client Islands | Supported | Supported (the Worker build writes their JS) | Supported (the render program writes their JS with the pages) |
| Images and fonts of `assets/` | Supported | Supported | Not supported in the render package yet |
| Rendering code in the production Wasm | Yes | No for a page given as `Page::at(pattern, load)`, with or without `.layout(f)` after it (its `load`, the layout's function and the templates only they use are left out of the Worker); a `PageBody` is kept, and the build warns | No |
| Files at a fixed URL (`/favicon.ico`, `/robots.txt` and the like) | Supported (`public/`) | Supported (`public/`; also from the post-processing step or the render program) | Supported (`public/` of the site, not of the render package; also from the post-processing step or the render program) |
| Node.js and Wrangler needed to build | No | No | No |
| Sample | `examples/shop`, `examples/law` | `examples/prerender-worker` | `examples/guide` |

### Optional features

Hermet builds into a site only what the site uses. A feature that a site turns on in its `Cargo.toml` adds its code to that site's build, and a site that does not turn it on has none of it, in its Worker's Wasm or anywhere else. Forms, APIs, sessions and rate limits need no feature: their code is in the Worker when the site's manifest has them. A small site stays small as Hermet gains features.

| Feature | For | Default |
|---|---|---|
| `markdown` | Pages generated at build time from a folder of Markdown ([`App::markdown`](#the-docs-template-a-site-of-markdown-pages)) | Off |
| `locales` | Serving a site in its languages: the routing per language and the pages in each language ([Serving a site in its languages](#serving-a-site-in-its-languages)) | Off |

Turn a feature on for the `hermet` dependency in the site's `Cargo.toml`, one or both:

```toml
hermet = { git = "…", tag = "…", features = ["markdown", "locales"] }
```

What needs a feature does not compile without it, and the message names the feature to add (`hermet::markdown!` without `markdown`; `.locales()`, `.only_in(…)`, `.unlocalized()` and `{hermet:lang}` without `locales`).

### Development workflow (with or without Wrangler)

There are three ways to develop: without a local Worker (A), with `hermet dev` (B; workerd alone, since 2026-11-29), or with Wrangler's `wrangler dev` (C). Deployment is the same for all: `hermet deploy`, or `hermet deploy --no-build` if CI builds and deploys in separate jobs (see [hermet deploy](#hermet-deploy)).

| | A. Develop without a local Worker | B. `hermet dev` | C. `wrangler dev` |
|---|---|---|---|
| Wrangler (and Node.js) on the developer's machine | Not needed | Not needed | Needed |
| What you can check locally | `hermet check` (`--deploy`, `--full`), `cargo test`, `hermet build` (static generation included), the public-directory check (`hermet check-public`), and the generated HTML (`.hermet/public`) | Everything in A, plus the Worker's responses (routes, redirects, 404s, middleware, Islands, forms), responses with `_headers` and `_redirects` applied, statically generated pages, D1, KV and R2 with local data, and the site's own caching and purging (which pages are cached, that a write purges them) on local stand-ins | Everything in A, plus the Worker's responses, responses with `_headers` applied, Service Workers, R2, and statically generated pages |
| Where you verify the Worker's behavior | On Cloudflare, after deploying | In `hermet dev`; what Cloudflare itself does (its cache, the purge rate limit, D1, KV and R2 as services) after deploying; see [Local vs. production](#local-vs-production) | In local `wrangler dev` (Workers Cache and purge only after deploying; see [Local vs. production](#local-vs-production)) |
| Sites it serves | Any | Sites with D1, KV, R2, queues, Workers AI (answers the site supplies), images (sent as they are, not resized), Durable Objects, vars and public files, static generation included. Cron triggers are run by hand (`hermet dev cron`), and an incoming email is handed over by hand (`hermet dev email`) | Any |

No CI build needs Wrangler either:

| Kind of site | Wrangler in the CI build |
|---|---|
| No static generation (the build is worker-build; `examples/shop`, `examples/law`) | Not needed |
| Static generation (`[package.metadata.hermet.prerender] native = "…"`; `examples/guide`, `examples/prerender-worker`) | Not needed (the pages are rendered by a program of the site's, natively) |
| The deploy job (`hermet deploy --no-build`) | Not needed (only Rust and `hermet`; neither the site's `build.rs` nor worker-build runs) |

The Hermet CLI builds and deploys a site without Node.js or Wrangler. The example CI workflows of the samples use Node.js 22 or later for one step of their own: a script checks the build's outputs and copies them into the fresh checkout of the deploy job. For a working example to adapt to your own CI, see [docs/ci-examples/deploy-guide.yml](docs/ci-examples/deploy-guide.yml) (`hermet build` and check → hand over the artifacts → `hermet deploy --no-build`). The guide sample is configured in `cloudflare.rs`, so three things are handed over together: the Worker's folder (`build/`), `.hermet/public`, and the build record `.hermet/build-record.json`; `hermet deploy --no-build` sends nothing unless they match.

**A. Develop without a local Worker**

`hermet` is all that is installed (see [Prerequisites](#prerequisites)). `hermet check-public` is the check of the public folder; the same check is also a command of its own, `hermet-check-public` (`cargo install --path crates/hermet-build --bin hermet-check-public` in a clone of this repository), which the samples' CI uses.

```sh
hermet check                  # configuration, templates, CSS, Client Island JS (the site's own code is not compiled)
hermet build                  # builds mode default (and runs static generation when the site uses it), without a token
cargo test                    # the parts of the site that run natively
hermet check-public           # checks all of .hermet/public before it is served
```

When the site does not compile, the error is the compiler's (`error[E…]`, with the file and the line). worker-build then ends with a few lines of its own ("Compiling your crate to WebAssembly failed", and the command it ran), and `hermet` with `Failed: build` (for a site with static generation, `Failed: static generation. The new HTML and _headers were not applied.`). worker-build's stack backtrace is not printed, even with `RUST_BACKTRACE` set: it says nothing about the site. `RUST_LIB_BACKTRACE=1 hermet build` shows it.

`hermet` does this by starting the build command with `RUST_LIB_BACKTRACE=0`, unless that variable is already set. The variable reaches what the command starts, so with `RUST_BACKTRACE` set, an error that the site's own `build.rs` or a proc-macro reports with a captured backtrace (anyhow, `std::backtrace::Backtrace::capture()`) loses the backtrace as well; a panic keeps it. `RUST_LIB_BACKTRACE=1` brings it back. In static generation the variable goes to the command of the build step, including one the site names in place of worker-build (`[package.metadata.hermet.prerender] build`), and not to the render program or the `assemble` command.

`examples/guide` renders natively, but it still uses fhl (v0.8.0) to convert the Markdown body. Put it on your PATH or point the `FHL` environment variable at the executable. (For CI, see `.github/actions/hermet-tools/action.yml`, which downloads the release binary and verifies its SHA-256.)

**Testing with a script on `workers.dev`.** Cloudflare runs [Browser Integrity Check](https://developers.cloudflare.com/workers/configuration/routing/workers-dev/#browser-integrity-check-on-workersdev) on every request, including preview URLs. Some default `User-Agent` headers (for example, Python's `urllib`) can cause error 1010 before the Worker runs. There is no entry in the Worker's logs. Cloudflare recommends sending a `User-Agent` that identifies your program. The check is always on for `workers.dev`. If you need an exception, use a custom domain and a configuration rule that turns the check off only for the paths that need it.

You verify the Worker's behavior after deploying. Deploy to a Worker separate from production (another mode) and open the workers.dev URL that is printed. For a site created with `hermet new`, add a mode `dev` with its own Worker name to `cloudflare.rs`:

```rust
pub fn site() -> Site {
    Site::new(default).mode("dev", dev)
}

fn dev(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(Worker::new("my-site-dev").compatibility_date("2026-11-13")))
}
```

```sh
export CLOUDFLARE_API_TOKEN=…      # for how the account is chosen, see "hermet deploy" below
hermet check --mode dev            # can mode dev be deployed with hermet deploy? (makes no API calls)
hermet deploy --mode dev           # builds and deploys mode dev's Worker
```

- Pass the same `--mode` to both the check and the deploy. Without `--mode`, the deploy checks look at mode `default`.
- A mode's function returns its whole configuration: a site that uses D1 or KV gives mode `dev` its own development storage there. (`examples/shop` is the example: its mode `dev` reads its Worker name and storage IDs from environment variables, and the example under [hermet deploy](#hermet-deploy) shows how to create the storage.)
- Anyone who knows a workers.dev URL can open it.
- You deploy every time you want to try a change.
- `hermet deploy` cannot yet upload a version without changing production (the equivalent of `wrangler versions upload`). It applies the preview URL setting and reports whether preview URLs are enabled.
- The generated HTML is readable under `.hermet/public`, but its links are absolute paths such as `/guide/…/` and the CSP from `_headers` is not applied, so opening a file directly does not behave like the site.

**B. Develop with `hermet dev`**

```sh
hermet dev                   # builds mode default for development, then serves http://127.0.0.1:8787 (--port to change)
hermet dev --no-build        # the build in place (it must match its build record, as for hermet deploy --no-build)
hermet dev --fresh           # empty local storage first
hermet dev --mode dev        # another mode of cloudflare.rs
```

- It runs the site on workerd, the runtime Cloudflare runs Workers on. Neither Node.js nor Wrangler is used, and nothing is sent to Cloudflare: the D1 and KV IDs in `cloudflare.rs` are not used.
- **It builds for development.** The checks and the steps are those of `hermet build`, and the Worker is compiled without optimization (`worker-build --dev` in place of `worker-build --release`, with the same features), so a change appears sooner. On Linux with 4 cores, on the site `hermet new` makes, a change of one word in `src/pages/home.html` was served after about 1.9 seconds (the middle of 10 changes, 2027-01-01); with the optimized build it was 11.7 (of 6 changes, 2026-12-30).
  - What differs from the Worker a deploy sends: the code is slower and the Wasm larger (5.1 MB instead of 0.8 MB for that site), and Rust's checks for development are on. An integer that overflows panics here, where a release build wraps it unless the site's `[profile.release]` sets `overflow-checks`, and `debug_assert!` runs. A panic ends the request with a 500 in both. Look at CPU time, the size of the Worker and its startup time with the build a deploy sends.
  - Cargo compiles the site first, and worker-build is started when that succeeded (`hermet build` and `hermet deploy` do the same). worker-build ends a whole number of seconds after it started, and one that stops on an error makes the next one wait about 5 seconds. On the same site, the change that fixes a compile error was served after about 2 seconds, where it took about 6 (the middle of 5, 2027-01-01). A build command of the site's own, and worker-build with options other than `--dev`, `--release` and `--features`, is run as it is.
  - **worker-build is not started when it would write the same files again** (`hermet build` and `hermet deploy` do the same). Hermet keeps what worker-build wrote in `.hermet/worker-build/`, for development and for a deploy apart. The next build puts it into `build/` again when the Wasm Cargo compiled is the same byte for byte, and so is everything else that decides the files: worker-build and its arguments, `Cargo.toml`, `Cargo.lock`, a `package.json` beside a crate's `Cargo.toml`, the environment variables the tools read (names that begin with `WASM`, `BINARYEN`, `COREDUMP` or `RUN_TO_COMPLETION`), and a tool named by one of them (`WASM_OPT_BIN`). A file that changed is found by its contents, and a kept file that is missing or changed is not used. When one of these cannot be told (the tool named is a script, for example), worker-build runs as usual. Nothing is kept from a build that failed, or when one of these files was saved while worker-build ran; the files kept before stay, and are used again when the code is back to what it was. Other files you have in `build/` are neither kept nor changed. As in every worker-build, `snippets/` and `worker/` are replaced as a whole, and files whose names begin with `index_bg.wasm.` are removed. On the same site, a change in the Rust of its page, which is generated at build time, was served after about 0.9 seconds, where it took about 1.9 (the middle of 5, 2027-01-01), and a `hermet build` with nothing changed took 0.5 seconds, where it took 2.5. A change of CSS or of an HTML template gives another Wasm, so worker-build runs. Deleting `.hermet/worker-build/` is always safe.
  - It has no debug information (`CARGO_PROFILE_DEV_DEBUG=0`), which takes time and disk space to write; the message of a panic still has its file and line. To have it, set `debug` in `[profile.dev]` of `Cargo.toml` or of Cargo's configuration, or set that variable yourself: `hermet dev` then leaves it as you set it.
  - A site with static generation has its pages rendered while the Worker is compiled. The render program is compiled into `target/hermet-render` in the site folder, apart from the other builds in `target`, so that the two builds do not wait for each other. The folder is there also when Cargo's own `target` is elsewhere (in a workspace, for example). `cargo clean` then leaves it, and you can delete it.
  - Two libraries of that render program, `hermet-syntax` and `pulldown-cmark` (the second only with the `markdown` feature), are compiled with `opt-level = 1`, because most of the rendering time is theirs. On the 746 pages of hermet.build (Linux, 4 cores, 2027-01-01) a change was served after about 3.4 seconds instead of 4.9, and the first build took about 3 seconds longer. A site with few pages gains nothing from it, and its first build took about 2 seconds longer. On GitHub's Windows runners the first build of either took about 9 seconds longer (of 84 and 104). The site's own code, the Worker and `hermet build` are compiled as before.
    - An `opt-level` of the site comes first: with one in `[profile.dev]` or its `package."*"`, or in `CARGO_PROFILE_DEV_OPT_LEVEL`, `hermet dev` sets none. An entry for one of the two libraries in `[profile.dev.package]` leaves that library to the site, whatever the entry sets. Both `Cargo.toml` and Cargo's configuration count, in the site folder and the folders above it, as does the configuration in Cargo's home. To have neither library optimized, write `opt-level = 0` in `[profile.dev]`.
  - To run that build: `hermet build`, then `hermet dev --no-build` (with the same `--mode`).
  - A development build is not deployed. Its build record says what it is: `hermet deploy --no-build` stops before calling the API, and `hermet deploy` makes its own build. `hermet dev --no-build` takes a build of either kind and says when it is a development build.
  - A site with static generation that names its own build command (`[package.metadata.hermet.prerender] build`) is built with that command here too, as in `hermet build`, and its pages are rendered after it.
- workerd is one pinned version (1.20261217.1, the one Wrangler 4.177.0 ships). The local comparison tests for Static Assets, R2, D1 and KV use responses recorded with Wrangler 4.177.0. Updating workerd leaves those recordings unchanged. The first run downloads its package for your OS and CPU from the npm registry to the cache folder (`$XDG_CACHE_HOME` or `~/.cache`, then `hermet/workerd/<version>/`; `%LOCALAPPDATA%` on Windows), checks its SHA-256 against the value in the CLI, and unpacks the executable with `tar`. The CLI also checks the executable against its own pinned SHA-256 each time it resolves the cached path. If the check fails, remove that cached executable and retry. To use a workerd already on the machine (offline, or a CI cache), set `HERMET_WORKERD_BIN` to it. Run on Linux x86-64, macOS arm64 and Windows x86-64 (GitHub's runners; `.github/workflows/cli-os.yml`, started by hand, runs the CLI's tests, the shop on `hermet dev` and the two comparison tests on the last two); the other two packages (Linux arm64, macOS x86-64) are pinned by hash and were not run.
- On Unix, `hermet dev` creates each mode's folder (`.hermet/dev/<mode>/`) and its `state` and `mail` folders with permissions `0700`. It also sets those permissions on existing directories at startup.
  - If any of these paths is a symbolic link, Hermet leaves the target's permissions alone. The link must point to an existing directory with no permissions for group or others. Otherwise startup stops. For a directory dedicated to Hermet, run `chmod 700` on the target. If the directory is shared, point the link to a separate private directory instead.
  - `hermet dev --fresh` removes the link, leaves the data in the target directory untouched and recreates any folders it needs as ordinary directories.
- What stands in for Cloudflare, each a small script the CLI hands to workerd (`crates/hermet-cli/src/dev/`):
  - **Public files** (`.hermet/public`, the pages of static generation included): answered before the Worker, as Static Assets does with its default settings. A page's `index.html` answers its folder's URL (`/notes/hello/`), and the other spellings of the same page (`/notes/hello`, `/notes/hello/index.html`) get a 307 to it. `_redirects` is applied first (static and pattern rules, the statuses 301, 302, 303, 307, 308, and 200 for another file's content); a rule that breaks a limit is left out and listed at start. `_headers` rules (patterns with `*` and `:name`) are added to every answer given here. These follow the asset worker of the Wrangler version Hermet is tested with: `crates/hermet-cli/tests/front/run.sh` compares 291 answers with the ones that Wrangler gave (its oddities included: a pattern with two `*`, or with a `:name` that begins another `:name`, matches nothing there and here; here it is listed at start). Not here: `ETag` and `If-None-Match`.
  - **D1**: each binding is a database in workerd's own SQLite, kept in `.hermet/dev/<mode>/state`. For each binding with a folder `db/migrations/<BINDING>/`, the files not applied yet are applied at start, in the same order and with the same history table (`hermet_d1_migrations`) as `hermet d1 migrate`. A file changed after it was applied stops the start; `--fresh` begins again. What a Worker gets back from the binding (`exec`, `all`, `run`, `first`, `raw`, `batch`; the value types; the errors and their words; a failed batch leaves nothing) is as Wrangler's local D1 gives it: `crates/hermet-cli/tests/d1/run.sh` compares 55 answers with the ones that Wrangler gave. It then runs SQL files longer than the limit of one statement, as `--file` and as migrations: all of a file or none of it, and where one statement ends (`files.mjs`).
  - **KV**: each binding is a namespace kept the same way (a write is read back at once). `get` (one key or a list of up to 100, by type), `getWithMetadata`, `put` (expiration, TTL, metadata), `delete` and `list` (prefix, limit, cursor) answer as Wrangler's local KV does, with the same limits and refusals (a TTL below 60 seconds, a key over 512 bytes, metadata over 1024 bytes, a value over 25 MiB): `crates/hermet-cli/tests/kv/run.sh` compares 136 answers with the ones that Wrangler gave.
  - **R2**: each binding is a bucket kept the same way (values in rows of 1 MiB). It has `head`, `get` (a range, a `Range` header, `onlyIf`), `put` (HTTP and custom metadata, checksums, `onlyIf`), `delete` and `list` (prefix, delimiter, limit, cursor), written after Wrangler's local R2: `crates/hermet-cli/tests/r2/run.sh` compares 92 answers with the ones that Wrangler gave. Multipart uploads are not there (refused).
  - **The Shared Renderer's cache and purge**: kept in memory between the Gate and the Shared Renderer. A cacheable page is a MISS and then a HIT (`x-hermet-shared-renderer-cache`), per member type where the page is, and `ctx.purge` removes what it names (`Purge::Page`, `Tag`, `Prefix`, `Everything`). It stores what the Shared Renderer marks `public` with a `max-age`, as production does, a page's 404 included.
- Secrets are not in `cloudflare.rs`. Local values go in `.dev.vars` in the site folder, one `NAME=value` per line (do not commit it; `hermet new` lists it in `.gitignore`). A name that is also a D1, KV, R2, email, Rate Limiting, queue, Workers AI, Images or Durable Object binding stops the start. The session key is not a line of this file: `hermet dev` makes a local one itself ([the session cookie and the session keys](#the-session-cookie-and-the-session-keys)), and a name that starts with `HERMET_SESSION_KEY_` stops the start too.
- **Only requests for `localhost`, `127.0.0.1` and `[::1]` are answered.** A request for another host name gets 403, before the site or a public file is reached, and the answer names the host. `hermet dev` listens on 127.0.0.1, which limits who can connect and not the name a request is for: a page on another site whose host name is made to resolve to 127.0.0.1 would otherwise reach the local site under its own name, and the browser would treat its requests as same-origin. To open the local site under another name (a name in the hosts file, a tunnel, a proxy for a phone on the same network), allow it: `hermet dev --allow-host dev.example.test` (may be repeated; a host name only, without a port). Run by `crates/hermet-cli/tests/front/run.sh`.
- **No one comes from Cloudflare Access** until a person is named with `--access-email <address>`: a page, a form or an API with `cloudflare_access` answers 403 ([how it works](#pages-forms-and-apis-for-people-let-in-by-cloudflare-access)).
- Until the migration files are applied, every request is answered 503: no page is rendered from a half-made database (or kept by the cache stand-in). `Ready:` is printed once requests reach the site.
- What it does not serve stops it before anything is built: public-file options beyond the folder (`html_handling`, `not_found_handling`).
- **A binding that sends email sends nothing.** Each message is written to the log and kept as a JSON file under `.hermet/dev/<mode>/mail/<BINDING>/` (from, to, subject, text, html and the rest; `"sent": false`), so a person or a test can read what the site would have sent. The log shows control characters in the subject as escapes. The saved message keeps the original subject. `--fresh` removes them with the rest of the local storage. The stand-in refuses what Cloudflare refuses whatever the account, with the same `code`: an address that is not one or a message with neither text nor html (`E_VALIDATION_ERROR`), more than 50 recipients (`E_TOO_MANY_RECIPIENTS`), a recipient or a sender outside the binding's restrictions (`E_RECIPIENT_NOT_ALLOWED`, `E_SENDER_NOT_VERIFIED`), and a message with no recipient (a `TypeError` without a code). What depends on the account passes locally: verified destination addresses, sending domains, the plan, and the limits.
- **A Rate Limiting binding counts exactly, in memory.** With a limit of 30 a minute, 30 calls with one key pass in a minute of the clock and the 31st is refused; the counts are gone when `hermet dev` stops. Cloudflare counts approximately and lets more calls pass (see [Limiting requests](#limiting-requests)). Requests carry no `cf-connecting-ip` here, so every guest is one client for a limit counted per client.
- **Queues are local, kept in memory.** A binding that sends is workerd's own queue binding, served by a script of the CLI, and each queue the site receives from is delivered to the site's queue handler by itself, a moment after the send. As on Cloudflare, a batch holds up to `max_batch_size` messages, each message is acknowledged or retried on its own, and a message is delivered `max_retries` + 1 times at most, then moved to the consumer's dead letter queue (dropped when it has none); a send over Cloudflare's limits (128 KB a message, 100 messages and 256 KB a batch) is refused. Nothing is waited for: a batch starts at once (`max_batch_timeout` is not waited for), a retry is delivered again at once (the consumer's `retry_delay` is printed with it, not waited for), and a delay asked for with a send is not waited for. Batches are handled one at a time, which is within any `max_concurrency`. Every delivery is printed with the queue, the consumer, the message's ID and how it ended (`done`, `retried`, moved, dropped); the reason of a retry is the line Hermet's runtime logs before it. A message for a queue the site has no consumer for (a queue another Worker receives from, a dead letter queue nobody reads here) is kept, up to 1000, and said. The messages are gone when `hermet dev` stops, and when it starts the site again after a change. A message serialized with v8 (`QueueContentType::V8`) is refused: JSON, text and bytes are delivered.
  - `hermet dev queue <CONSUMER> '<JSON>'`, from another terminal in the site folder, puts one message into the queue of that consumer and waits until it is finished: `Done` (exit status 0) when the consumer finished it, `Failed` (1) with the number of deliveries when it was moved to the dead letter queue or dropped. A name that is not a consumer of the mode, and a message that is not JSON, are refused.
- **No model of Workers AI is called, and nothing is billed.** A call is answered from the site's `dev/ai.json`, and a call that no entry there fits fails, with the model's name in the output: see [Workers AI](#workers-ai-calling-a-model). The binding is workerd's own, so a value, a stream or an error reaches the site's code the way it does in production; only the network side is replaced (`crates/hermet-cli/tests/ai/run.sh`). A mistake in the file stops the start, or leaves the version from before in place.
- **No image is resized.** An [image route](#images-at-several-widths-app-images) answers every width with the original, as it is, and the start-up lines say so. Which URLs are answered, the format a browser takes, the cache and the errors are the site's own flow, and work as they do in production.
- **Durable Object classes run as they are, in the same local Worker.** They are the site's own code, so nothing stands in for them: workerd runs each class the mode declares with a storage, a binding reaches it, and an alarm a class sets fires. Each class keeps its objects under `.hermet/dev/<mode>/state`, with the other local storage: they are there at the next start, and `--fresh` empties them. A class declared as renamed or deleted is not renamed or deleted locally (that is done at Cloudflare, by `hermet deploy`): objects made locally under the old name stay on the disk, the new class starts without them, and the start-up lines say so. A class named `HermetDevAccess`, `HermetDevCron` or `HermetDevQueue` stops the start (the local Worker has entry points of those names).
- These stand-ins check the site's own flow. They are not Cloudflare's cache, D1, KV, R2, Email Service or Queues (a Durable Object class is not a stand-in: it is run by workerd, one instance per name in this one process): the purge rate limit, the time a purge takes to reach every data center, eviction, replication and size limits are not there, a path prefix purge matches by plain text prefix, and a queue's waits, the order of its deliveries and a second delivery of a finished message are not there. Verify those after deploying.
- **A change in the site folder is built and served.** While `hermet dev` runs it looks at the site folder (every 0.1 seconds, less often when looking at all of it takes longer than a hundredth of a second; no file-watching library): every file except what a build writes directly under it (`.hermet`, `build`, `target`; a folder of that name deeper down, `src/pages/build` say, is looked at), and at any depth `node_modules`, names that start with a dot other than `.dev.vars`, and the files editors leave while saving. A link to a folder is followed. `--watch <path>` adds a folder or a file outside the site folder (repeatable), for example a crate the site depends on by path; a path that is not there stops the start. When something changed, it says which files and builds as at start:
  - While the build runs, the version from before keeps answering, its public files included: they are served from a copy (`.hermet/dev/<mode>/public`), so a build that rewrites `.hermet/public` does not change what is served. The copy for the new version is made before the one from before is stopped.
  - A build that passes takes its place: the workerd from before is stopped and a new one started on the same port and the same local storage, with the migration files not applied yet applied. Before the one from before is told to stop, the connections that stay open (WebSockets, and the one the open page waits on) are closed, and a request it is still answering has 5 seconds to finish. Until the new one is ready (well under a second on Linux, unless such a request or a migration file takes longer) requests are refused or get a 503. The Shared Renderer's cache stand-in starts empty; D1, KV and R2 data stay. `--fresh` empties the storage at start only.
  - **The open page loads again by itself** once the new build is served. `hermet dev` adds a small script to the end of each page a browser opens, and its hash to the page's Content-Security-Policy; the build and what a deploy sends do not have it, and with `--no-watch` or `--no-build` it is not there either. The whole page is loaded again, so text typed into a form and what a Client Island holds in memory are lost. A page that is the answer to a form sent with POST is left as it is, and a hidden tab waits until it is shown. While a new build takes over, the browser's console can show that the connection to `/__hermet_dev/events` or a WebSocket ended.
  - When files change again while a build runs, that build is not served, and the next one has them; after two in a row, one is served all the same. So several saves in quick succession load the page once in most cases.
  - A build that fails leaves the version from before in place: the error is printed in the terminal, the open page stays as it is, and the next change is built.
  - The site's `Cargo.lock`, when a build wrote it, is not a change: Cargo writes it for a site that has none (a new site) and brings it in step when `Cargo.toml` changed, and the build was made with it. So the first `hermet dev` of a new site builds once. This is the lock file of the site's Cargo workspace only; another `Cargo.lock` that is watched (a workspace of its own under the site folder, a `--watch` path) is a change like any file. The site's `Cargo.lock` changed while no build runs (`cargo update`) is built.
  - A build whose output is the same as what is served (the same configuration, Worker files, public files, `.dev.vars` and migration files) restarts nothing.
  - If the new one cannot start after the one from before was stopped (a migration file that fails, for example), nothing is served until the next change builds; `hermet dev` says so.
  - Run on Linux, macOS and Windows (`examples/min-form/tests/watch.mjs`; the open page, in Chromium on Linux: `examples/rooms/tests/watch.mjs`; a new version that cannot start: `examples/shop/tests/watch-migration.mjs`).
  - `--no-watch` turns this off; with `--no-build` it is off (there is nothing to rebuild with). A script that starts `hermet dev` and writes into the site folder should pass one of them, and so should a test that compares a page's HTML or its Content-Security-Policy with what a deploy serves.
- Stopping `hermet dev` stops workerd: with Ctrl-C everywhere; on Linux and macOS also when `hermet dev` is sent SIGTERM or SIGHUP (it tells workerd to stop and ends when workerd has, with exit status 0); on Linux also when it is killed outright. On Windows only Ctrl-C does. Run: SIGTERM on Linux and macOS; on Windows, `kill` from Git Bash (no workerd and no open port were left; `kill` ends `hermet dev` outright there, so `admin.json` may stay, and the next `hermet dev` of the mode starts and writes its own) and Ctrl-C in the console of `hermet dev` (`scripts/check-hermet-dev-ctrl-c.ps1`: `hermet dev` and workerd ended and the port closed; `admin.json` stayed, and the next `hermet dev` removes it).
- **`hermet dev exec [options] -- <command>` runs a test against the site.** It builds and starts the site as `hermet dev` does, runs the command once the site answers (the build passed and the migrations are applied), stops the site, and ends with the command's exit status: `hermet dev exec --mode local --fresh -- cargo test --test e2e -- --ignored`. The command can be anything (`cargo test`, a Python or Node.js script).
  - The command runs in the folder `hermet dev exec` was started in, with the site's address in `HERMET_DEV_URL` (`http://127.0.0.1:<port>`, and with a [base path](#a-whole-site-under-a-path-base_path) `http://127.0.0.1:<port>/blog`: put a path of the site after it) and the mode in `HERMET_MODE`. `hermet dev d1`, `kv`, `r2`, `cron` and `queue`, started by the command in the site folder with the same `--mode`, reach the running site.
  - `--mode`, `--fresh`, `--no-build`, `--dir`, `--allow-host` and `--access-email` mean what they mean for `hermet dev`. `--port` too, but without it the site takes a free port, given by the operating system as workerd starts to listen. Files are not watched (`--watch` and `--no-watch` are refused): the command sees one version of the site until it ends.
  - A site that does not build or start is a failure (exit status 1), and the command is not run. A command that cannot be started is 127, and one that a signal ended is 128 and the signal's number.
  - What the site logs goes to `.hermet/dev/<mode>/exec.log`, so that the command's output stays readable. When the command fails, the last 100 lines of it are printed.
  - Ctrl-C, SIGTERM or SIGHUP sent to `hermet dev exec` stops the command and the site; the exit status is then 128 and the signal's number (130, 143, 129). When its input is not a terminal (in CI), what the command started is stopped with it. When it is a terminal, Ctrl-C reaches those by itself, and a SIGTERM stops the command alone. `hermet dev exec` has not been run on Windows.
  - A test in Rust to copy: `examples/queue/tests/e2e.rs`. It sends the form, reads the table in D1, and waits for what the queue's consumers do after the answer. It is `#[ignore]`d, so that a plain `cargo test` says it was skipped and why. A site is a `cdylib` alone, so a file in `tests/` cannot `use` it: the test checks what the site shows over HTTP and through `hermet dev d1` and `hermet dev queue`. Its HTTP client, `ureq`, is a dev-dependency and is not in the Worker.
- **Cron triggers are not fired on their schedule.** Run the scheduled job (`App::cron`) once, from another terminal in the site folder, with `hermet dev cron`: it runs as the mode's cron trigger would, and prints `Done` once the scheduled handler has returned, together with what it handed to `ctx.waitUntil`. The exit status is 1 when the handler threw (a panic included; the error is in the output of `hermet dev`) or the Worker has no scheduled handler. A job that reports its own failure and returns is `Done`: when `App::cron` returns `Err`, Hermet logs it and the handler returns, as on Cloudflare, so look at the output of `hermet dev`. A mode with several cron triggers needs `--cron "<expression>"`, which must be one of them. The way in is the same as for the two commands below (`admin.json`), so a page open in a browser cannot start the job.
- **Email that arrives** is handed over by hand, from another terminal in the site folder: `hermet dev email <file> --from <address> --to <address>` gives one message to the site's handler ([Receiving email](#receiving-email)).
  - The file is the whole message as servers send it: headers, an empty line, body. A message saved from a mail program (`.eml`) will do. It is handed over byte for byte. `--from` and `--to` are the addresses the servers use, and both are needed, because the headers can say something else. An empty `--from ""` is what a server uses for a notice that a message could not be delivered.
  - `Done` (exit status 0) when the site accepted the message, `Failed` (1) when it rejected it, with the reason, or did not accept it for now, with the error in the output of `hermet dev`. What the handler forwards or replies is printed, and nothing is sent.
  - A message that failed is not sent again by itself. Run the command twice to see what the site does with a message that arrives a second time.
  - What only Cloudflare knows is not checked: whether a destination address is verified, and what `reply` asks of the sender's domain (DMARC). A message over 25 MiB is refused, as there.
- **The local D1, KV and R2 of a running `hermet dev`** can be read and written from another terminal, in the site folder: `hermet dev d1 <BINDING> "<SQL>"` (prints the result as JSON), `hermet dev d1 <BINDING> --file <file>` (every statement of an SQL file, or none of them: for test data that is not a migration; the file can be of any length, and one statement at most 100,000 bytes, as on D1), `hermet dev r2 <BINDING> get <key> | put <key> --path <file> [--content-type <type>] | delete <key> | list [--prefix <p>]`, and `hermet dev kv <BINDING> get <key> | put <key> <value> [--ttl <seconds>] | delete <key> | list [--prefix <p>]`, with `--mode <name>` for another mode. `kv put <key> --path <file>` takes the value from a file (for a value that is not text). `kv get` prints the value as stored, with no newline added; put `--` before SQL or a value that starts with `--`; an empty key is refused (in `kv`, also `.` and `..`; an R2 key travels in the query, so those are only characters there). They reach only that local storage, never Cloudflare, and say so when no `hermet dev` of that mode is running. `hermet dev` leaves the way in (an HTTPS port on 127.0.0.1, a certificate and a token) in `.hermet/dev/<mode>/admin.json`, readable by you alone (the folder is 0700 and the file 0600 on Linux and macOS): written once the site is ready (after the migrations), and removed when it stops. On Windows, a `hermet dev` ended outright (`kill` from Git Bash, Ctrl-C) may leave it: storage commands then fail, and the next `hermet dev` replaces the file once the old port is free. The CLI trusts only the certificate of that run. It does not use a proxy or follow redirects. The site itself still uses HTTP. After upgrading, restart the development server with the same CLI you use for storage commands. Only one server can run for the same site and mode, even during a rebuild. If the previous run cannot be identified, stop it and check that workerd has exited before removing a stale `admin.json`. The shop's tests use them (`examples/shop/tests/store.mjs`), and so does the shared KV test site (`examples/shared-kv-checks/tests/shared-kv.mjs`, with `hermet dev cron`); the law sample's README loads its statute and its audio with `d1 --file` and `r2 put`.

**C. Develop with `wrangler dev`**

```sh
# A site created with hermet new (configured in cloudflare.rs; no package.json, so the version Hermet is tested with is named here).
# Wrangler has no file of its own to find: the build writes one per mode, and you pass it
hermet build                                                       # builds mode default and writes .hermet/wrangler/default.json
npx wrangler@4.177.0 dev --config .hermet/wrangler/default.json    # run in the site folder; serves http://localhost:8787 (--port to change)

```

- Wrangler runs the build command in that file (`hermet build --mode default`) when it starts, and again when the sources or `cloudflare.rs` change.
- The samples' READMEs describe the local run with `hermet dev` (workflow B), with its port, variables and local data ([examples/law/README.md](examples/law/README.md), [examples/shop/README.md](examples/shop/README.md)); none of them is set up for `wrangler dev`.
- The checks and tests from A work here too. Deploy the same way as in A (`hermet deploy`, from CI or by hand).

### Where each part of Hermet runs

| Role | Where and when it runs | What it does |
|---|---|---|
| **Builder** (`hermet build`) | At build time, locally or in CI | Checks the HTML, CSS, JS and configuration; collects the CSS; extracts Client Island JS; computes the CSP hashes; static generation |
| **Gate** (`exports.default`) | In the Worker, on every request handled by the Worker (cache off) | Authentication, members-only checks (`only_for`), checks for Cloudflare Access (`cloudflare_access`) and redirects; forms, APIs, webhooks and APIs for programs; requests the page from the Shared Renderer; renders Server Islands and streams them in the same response |
| **Shared Renderer** (`exports.SharedRenderer`) | In the Worker, behind Workers Cache (cache on; does not run on a HIT) | Renders the shared HTML (SSR) and checks its `data-island` placeholders and `{hermet:head}` (a mismatch returns 500 and is not stored); serves shared public files and public text; purges the cache when the Gate asks (`POST /__hermet/purge`) |
| **Patcher** (`hermet-patch`) | In the visitor's browser | Moves each `<hermet-patch>` that arrives later in the stream into its `data-island` element |

Files served by Static Assets (images and fonts of `assets/`, Client Island JS, statically generated pages) never reach the Worker, so the Gate does not run for them.

**The Gate and the Shared Renderer are two entrypoints of one Worker**, not two Workers (`#[event(fetch)]` and `#[event(fetch, entrypoint = "SharedRenderer")]` in `src/lib.rs`):

| | Gate | Shared Renderer |
|---|---|---|
| Called by | Requests from browsers (except what Static Assets serves directly) | Only the Gate, through `ctx.exports`. No public URL reaches it |
| Cache | Off: runs every time | On: on a HIT its code does not run |
| Receives | Cookies, the session, the query string, form and API input | The path only: the Gate rebuilds the request without the query, cookies or headers. In the props of the call (`ctx.props`), what the response is cached under: the Worker's version (for a page kept across deploys, what its HTML was made of in place of it), and for a page with HTML per member type the member type name; for a file that is the same for everyone (a `File` of `Api::get(shared(…), …)`), a single `Range` |

**Order within a page response.** Server Islands do not wait for the Shared Renderer. On a page that needs the session to decide what to serve (`only_for`, `redirect_with`, HTML per member type), the session is read first and the Islands start when the Gate requests the page from the Shared Renderer. On any other page the Gate requests the page and reads the session at the same time, and the Islands start when the session has been read. A fragment that finishes early is held until the shared HTML has been sent, then fragments follow in the order they finish. If the Shared Renderer returns anything other than 200, the Gate returns that response and sends no fragments. An Island registered twice on one page is caught by the Gate after the access decision and before the Shared Renderer request or any Island starts (that page returns 500).

**Why a small script (`hermet-patch`) instead of no JS.** Each way of avoiding JS gives something up:

- Embedding each Island at its placeholder, in document order: no script is needed, but a slow Island holds back all the HTML after it.
- Declarative Shadow DOM `<slot>`s filled by elements streamed later: no script and still streaming, but the page body lives in a shadow root, which constrains global CSS, `document.querySelector`, form association, `#id` anchors and ARIA ID references.

Hermet sends the shared HTML first and lets `hermet-patch`, about 1 KB written directly into `<head>` by `{hermet:head}` (allowed in the CSP by its hash; the fragments themselves carry no script), move the later fragments into the ordinary DOM.

## Writing a site

Site code is split into three layers.

| Layer | Role | Knows about | Does not know about |
|---|---|---|---|
| App (the manifest) | Declares entry points (pages, forms, APIs) and member types, and routes requests | Entry-point paths and kinds, `Cache`, `only_for`, `Member` | Page content, Islands, `User` |
| Pages and handlers | Render content, including any conditional rendering | Load, Islands, templates, `User` | Other entry points |
| Middleware (optional) | Blocks or redirects before the App; adds headers on the way out. Cannot produce content | `Request` (read-only), Cloudflare request metadata, `Bindings` (the site's D1, KV, secrets and variables) | The destination, `Member`, `User` |

You write two entrypoints, the manifest, and the Rust and HTML for each page and component.

**Files and folders.** The folder gives a file's role; file names are plain (`product.rs`, `product.html`; snake_case by convention):

| Folder | What goes there | `<script>` | CSS layer |
|---|---|---|---|
| `src/pages/` | Pages and their parts: `product.rs` (the view type and Load) and `product.html` | Not allowed (put JS in a component) | `pages` |
| `src/components/` | Everything else: shared parts (`badge.html`), the layout (`layout.html`), Server Islands (`cart.rs` + `cart.html`), and components with client JS (`counter.html`) | At most one per file; the build takes it out and serves it | `components` (`layout` for a file directly in `components/` whose name starts with `layout`) |
| `src/modules/` | Libraries and code that Client Islands share: one ES module per `.js` file (`uplot.js`), loaded with `import("uplot")` (see [Libraries and shared code](#libraries-and-shared-code-srcmodules)) | The folder holds JS only, no HTML | None |

- HTML anywhere else under `src/`, or with one of the old role suffixes (`.page.html`, `.server.html`, `.client.html`), stops the build (`html.unknown_role`), with where HTML goes.
- A template is a `.html` file: `hermet::template!` refuses any other name (`.htm` and so on). The build finds templates by that name before compiling, to take out their `<script>` and collect their CSS, so a template under another name would lose both without an error.
- A page and a component may share a name (`pages/cart.html` and `components/cart.html`). Two components whose `<script>` would be served under the same name (`components/shop/cart.html` and `components/admin/cart.html`) stop the build.
- **Which components render per-user data?** Not the file name or the folder: a component is a Server Island when a page's or a layout's template wires its render function in `islands { … }`. That function is called by the Gate and is the only place that receives the session. Everything else under `components/` is rendered by whoever calls it: into the shared HTML when a page's `load` does, into an Island's fragment when a Server Island's render function does. One component can be used both ways, with the same type and the same HTML: the knowledge base's article row is rendered by the Shared Renderer in the default view of `/tags/{tag}` and by that page's Server Island in the other orders and pages (`ArticleRow`, `src/components/tag_listing.rs`). The same holds for a form's 422 answer: the post form is rendered empty by the Shared Renderer on `/posts/new` and with the author's text by the form's handler (`Reject::Invalid`).
- **Components and their roles.** Everything under `src/components/` is a component:

  ```text
  Component (src/components/)
  ├── plain component : rendered as it is into whatever calls it: the shared HTML, or an Island's fragment (layout, badge, ...)
  ├── Server Island   : a data-island placeholder plus islands { … }, filled per user later in the response
  └── Client Island   : has a <script type="module"> and runs in the browser
      (one component can be both a Server Island and a Client Island, for example cart.html)
  ```
- **Where a part lives.** A small piece of HTML that one page or one component needs (a row, a note shown only sometimes, a link) is a template of its own, and it goes in the folder of the one that uses it:

  | The part | Where |
  |---|---|
  | Used only by one page's `load` | `src/pages/<page>/` |
  | Used only inside one component (a Server Island, a Client Island, a larger shared part) | `src/components/<component>/`; the component itself stays `src/components/<component>.rs` and `<component>.html` |
  | Used by several pages or components; the layout | directly in `src/components/` |

  ```text
  src/                                 (the knowledge base)
    pages/
      home.rs, home.html
      article.rs, article.html
      article/                         parts only article.rs renders
        paragraph.html, tag.html
      tag.rs, tag.html  …
    components/
      mod.rs
      layout.html                      directly in components/, named layout*: the layout layer
      article_row.html                 used by the home page and by tag_listing
      pager_link.html                  used by tag_listing and review
      search.html, next_field.html     Client Islands
      header.rs                        a Server Island
      header/                          its parts
        guest.html, logged_in.html, new_post.html, review.html
      tag_listing.rs, tag_listing.html     rendered by the Shared Renderer and by a Server Island
      tag_listing/
        empty.html, empty_back.html
      post_form.rs, post_form.html         rendered by the Shared Renderer and by a Server Island
      post_form/
        notice.html, error.html
      review.rs, review.html               a Server Island
      review/
        note.html, submitted.html
  ```

  `src/pages/` and `src/components/` then list the pages and the main components, and the one-line parts are under their owner's name. The shop and the law sample are arranged the same way (685115d): for example `shop/src/components/cart_detail/{empty,guest,row,table}.html`, `law/src/pages/article/{item,nav,paragraph}.html`; the parts that several pages or components use (the shop's `badge.html` and `product_link.html`, which two Islands list; the law sample's `link_row.html`) stay directly in `components/`. What the build checks, and what is only how the samples are written:
  - Checked: a part under `src/pages/` cannot have a `<script>`; a part in a component's folder is in the `components` CSS layer whatever its name (only a file directly in `components/` named `layout*` is the layout); two files may have the same name in different folders (`post_form/error.html`, `checkout/error.html`), unless both have a `<script>`.
  - Because of that last rule, a component with a `<script>` is `components/search.html`, not `components/search/index.html`: its JS is served as `/assets/<file name>.<hash>.js`, so every `index.html` with a `<script>` would ask for the same name.
  - **A part's type goes in the `.rs` of its owner. Only a shared part, which has no single owner, goes in `mod.rs`.** In the owner's `.rs` the type stays private (no `pub`), so the compiler keeps another page from using it; it is beside the code that fills it; and deleting the owner deletes its parts with it. That is why a page's part is in the page's `.rs` and not in `src/pages/mod.rs`. Its HTML is under `src/pages/<page>/` and not in `src/components/` for two reasons: `src/components/` then holds only what is shared, and a page and a component may have the same name (the shop's `cart` page and `cart` component), whose parts would otherwise be in one folder, `components/cart/`.
  - Recommended: a part that only fills values has no `.rs` of its own. `hermet::template!` works in any `.rs` of the site, so the build does not check this; it is for the reader. The part's type and its `template!` line are in the owner's `.rs` (private to it), and for a part that several pages or components use, in `src/components/mod.rs`. A `.rs` beside an HTML file (`cart.rs`, `cart.html`) then means work of its own (reading data, the function of a Server Island), and an HTML file alone (`badge.html`) means a part that only fills values: the list of files shows which is which without opening them. When many shared parts belong together, their types can be in one `.rs` for the group and not in `mod.rs` (the website's `components/guide.rs`, for the HTML files in `components/guide/`; it has no function). When the part grows work of its own, give it a `.rs` beside its HTML (`pages/article/error.rs`, `mod error;` in `article.rs`) and call it as a plain function.
  - The guide has the kinds of parts in one table, with where each one's HTML and type go: [The kinds of parts, side by side](https://hermet.build/guide/parts).
  - `mod.rs` is the file Rust reads for a folder: `src/components/mod.rs` is the module `components` (`mod components;` in `src/lib.rs`), and what it declares with `pub` is `crate::components::Badge` elsewhere. It also names the other `.rs` files of the folder (`pub mod cart;`); Rust does not read a `.rs` that no `mod` line names.
  - By convention: `render` is the name of a function wired in `islands { … }`, and of nothing else. A function that builds a part for any caller has another name (`PostForm::empty()`, `tag_listing::listing(&shared, …)`); taking `&Shared`, it serves a page's `load` and a Server Island alike. The name is for the reader: what keeps a page from calling an Island's function is its arguments (it takes the session).
  - A file's local CSS classes are named from its path, so a part in its own file cannot share a local class with its owner's file: give the part its own `<style>`, or put the class in `global.css`.
  - `components/` is not split into Islands and shared parts: being a Server Island is a registration, not a property of the file, and the same component is often both.
- **A component's `<script>` is a public asset.** The build takes it out of the file, and `{hermet:head}` loads it on every page (or only on the pages that have its element, with [`for`](#loading-a-client-islands-js-only-on-the-pages-that-use-it-for)), served without authentication. Write it as a custom element, and put no secrets or members-only logic in it. A natively rendered static generation package (`examples/guide/render`) cannot emit this JS yet (the build stops with `static_site.client_island`).

```rust
// src/lib.rs
#[event(fetch)]
async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
}

#[event(fetch, entrypoint = "SharedRenderer")]
async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
}
```

`hermet::cached_app!(manifest::app)` builds the manifest once in a Worker isolate (one running copy of the Worker) and gives the same one to the requests that follow. It takes the function, not its result. `hermet::cached_middleware!(middleware::middleware)` does the same for the middleware given to `gate_with`. An entry point that calls `manifest::app()` itself, as a site made before 0.11.0 does, still compiles and builds the manifest on every request: `hermet update` does not change a site's code, so change those lines by hand.

```rust
// src/manifest.rs
pub fn app() -> App {
    App::new(hermet::generated!())
        .sessions(Sessions::kv("SESSIONS").members([REGULAR, VIP]))   // the cookie holds only a user tag, an ID, the session's expiry and a MAC; the data is in KV. Routing looks only at Member
        .guest_redirect("/login")    // guests who open a members-only page are sent here
        // Every page must choose how long it stays in Workers Cache. The content (Load and Islands) is defined by the page's page()
        .page(Page::at("/about", about::page()).until_deploy())   // about's Load does not take Shared
        .page(
            Page::at("/products/{id}", product::page())
                .cache(Cache::Ttl(300))
                .tags(|p| vec![format!("product-{}", p.get("id").unwrap_or_default())]),
        )
        .page(Page::at("/members", members::page()).cache(Cache::Ttl(600)).only_for([REGULAR, VIP]))
        .page(Page::at("/offers", offers::page()).only_for([REGULAR, VIP]).cache(Cache::Ttl(600)))
        // State-changing entry points (the Gate checks Origin and more before calling them)
        .form(Form::at("/cart/add", cart::add))
        .api(Api::post(logged_in("/api/cart"), cart::add_json))
}
```

Only sites with login need `.sessions(…)` and `.guest_redirect(…)`. A site created with `hermet new` has neither.

### Pages

A page is a Load plus its Server Islands. The Islands are written where their placeholders are: in the page's template declaration (`islands { … }`), and the layout's in the layout's. Load receives only a read-only handle for shared data (`Shared`) and the path parameters (`RouteParams`).

Pages do not receive the query string (`?q=…`, `?sort=…`). The Gate requests the page from the Shared Renderer entrypoint with the path only, so the HTML is the same whatever the query. To vary content by a value the user chooses, put the value in a path segment (`/products/in-stock`, `/search/{q}`), let a Server Island of the page receive it ([`with query(…)`](#passing-the-pages-query-to-a-server-island-with-query)), or call an `Api::get` from a Client Island (it does receive the query, except at `shared(…)` and `bundled(…)`; see [Forms, APIs, and cache purge](#forms-apis-and-cache-purge)).

When several routes (pages and the GET APIs with who gets the answer on their path, described below) match one path, **segments are compared left to right and the route with a literal segment first wins**. Between `/docs/search` and `/docs/{slug}`, `/docs/search` wins. Neither the order in the manifest nor the kind of route matters.

```rust
pub struct ProductView { name: &'static str, price: String }
// product.html is a whole document (<head>…</head> and <body>). Its data-island="cart" is filled by cart::render
hermet::template!(ProductView, "pages/product.html", islands { "cart": cart::render });

// The load goes to Page::at as it is (see the manifest below); the Island comes with the view
pub async fn load(ctx: context::Page) -> Result<Option<ProductView>> {
    let Some(p) = catalog::find(ctx.params().require("id")?) else { return Ok(None) }; // 404
    Ok(Some(ProductView { name: p.name, price: catalog::yen(p.price) }))
}
```

**Reading a path value: `ctx.params().require("id")?` for one the route must have, `ctx.params().get("id")` for one that may not be there.** `require` returns an error when the route has no such name, which happens when the name here and the `{id}` in the manifest differ. The mistake is not caught at build time; it shows when the entry point runs, as what it is: a page's `load` answers 500 and the log says `load /products/1: no route parameter "idd" (the route has: id)`. A Server Island that uses it fails alone ("Could not load." in its place, the rest of the page is served), and a handler of `Api::get` answers 500. With `ctx.params().get("idd").unwrap_or_default()` the same mistake gives an empty value, and a product that exists answers 404 as if it did not. `get` stays for values that are optional, such as an Island in the shared layout that looks at `slug` only on pages that have one.

**A path value is the text, not the `%xx` spelling.** `/tags/c%2B%2B` gives `c++` and `/tags/%E6%86%B2%E6%B3%95` gives `憲法`, so the value can go to `WHERE tag = ?` as it is. A value that is not UTF-8, or that would hold a `/` (`%2F`), matches no route: the path answers 404. `+` stays `+` (it is a space only in a query). Fixed segments are compared as written.

```html
<!-- src/pages/product.html -->
<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>{name}</title>
{hermet:head}
</head>
<body>
<h1>{name}</h1>
<p class="price">{price} yen</p>
<div data-island="cart"><p>Checking your cart…</p></div>
</body>
</html>
```

`{hermet:head}` expands to the JS Hermet uses to insert Islands, plus the Client Island JS. The `data-island` element is a placeholder shown until the Server Island arrives.

If the build produces any JS or CSS (that is, if the site has a `data-island`, a component with a `<script>`, a `<style>`, or `src/global.css` anywhere), every page must place `{hermet:head}` exactly once inside `<head>` and close it with `</head>`. (`{hermet:head}` also carries the site's CSS, so leaving it out drops the styles too. Placing it inside a `<template>` or in `<body>` makes the Shared Renderer entrypoint return 500.) A page without the layout is itself a whole document (that is what lets it go to `Page::at` as it is), so it has its own `<head>` with `{hermet:head}`. In a site with no Islands, no `<style>`, and no `global.css`, `{hermet:head}` is empty and not required. `data-island` must be lowercase, double-quoted, non-empty, and free of interpolation.

| Manifest | Use it when |
|---|---|
| `.until_deploy()` | The page changes only when you deploy. Only pages whose Load cannot read `Shared` (`context::BundledPage` or `context::BundledMemberPage`, or a `load()` without arguments) can choose this |
| `.cache(Cache::Ttl(seconds))` | You can state the acceptable staleness in seconds |
| `.cache(Cache::Ttl(seconds)).keep_across_deploys(version)` | The same, and a deploy that did not change the page should not render it again ([Keeping a page across deploys](#keeping-a-page-across-deploys)) |
| `.cache(Cache::None)` | No staleness is acceptable (the Shared Renderer entrypoint renders it every time) |

**A deploy starts from an empty cache.** This holds for every response the Shared Renderer caches (pages, and the text and files of `Api::get` at `shared(…)` and `bundled(…)`), whichever of the three is chosen; the one exception is a page that chose to be kept ([Keeping a page across deploys](#keeping-a-page-across-deploys)). So a `Cache::Ttl` page is rendered again at its first request after a deploy, even when its seconds have not passed, and a change to a template shows at once. Files served by Static Assets and a browser's own copy are not part of this.

How Hermet does it: Cloudflare keeps a response of the Shared Renderer under the path and the props of the call (`ctx.props`). The Worker's cache is shared by its versions (`cross_version_cache`, which Hermet writes into every mode's configuration; `cloudflare.rs` has no setting for it), and the Gate names the Worker's version in the props of each call, so two versions never read each other's entries. The version comes from a binding Hermet adds to every Worker (`HERMET_WORKER_VERSION`, Cloudflare's version metadata). For a kept page the Gate names what the page's HTML was made of in place of the version. The Shared Renderer works out the same props for the response it is about to return and refuses the call, without storing, when it arrived with any other: nothing is cached under props Hermet did not choose. Without the version in the key, cached HTML would outlive its build: older HTML can name CSS or JS files that are no longer deployed, and the Gate sends the new build's Content-Security-Policy, which can refuse the older inline styles and scripts.

While a deploy spreads, the Gate of one version can reach the Shared Renderer of another, which refuses the call, or get an error from Cloudflare in its place. The Gate then renders that response itself, with the code of its own version, and it is not stored in Workers Cache (the browser gets the same `Cache-Control` as always, which for a public file lets it keep the file). The code gets the same input as in the Shared Renderer (the path and the props, never the cookies or the session), and the Gate logs a warning that names the path. A 404 or a 500 that is the site's own answer (a load that found nothing, or failed) is sent as it is: the load does not run again.

An until-deploy cache entry is rendered separately in each data center, whenever the first request arrives there. If Load could read a database, each data center could keep different content until the next deploy, so writing `.until_deploy()` on a page whose Load can read `Shared` (`context::Page`, `context::MemberPage`) is a compile error. Data that ships with the deploy is read directly, from Rust constants or `include_str!`.

```rust
pub fn page() -> BundledPageBody { framed(PageBody::bundled(load)) }
pub async fn load(ctx: context::BundledPage) -> Result<Option<AboutView>> { … }   // has no shared()
```

#### Keeping a page across deploys

A site with many pages made from data (articles, statutes, a catalog) renders each of them again after every deploy, in every data center, even when the deploy did not touch them (a fix to a form's handler, a change to the configuration). Such a page can keep its cached HTML across deploys.

**The number is the page's version.** With the same value, the HTML that the deploy before made can still be served. For a change after which the older HTML should not be shown any longer, raise it to a new value.

```rust
.page(Page::at("/articles/{id}", pages::article::load).cache(Cache::Ttl(86_400)).keep_across_deploys(1))
```

An entry made before a deploy is used after it when all of these hold:

- **The page chose it.** Nothing changes for a page that did not.
- **The new build is the same in what the page's HTML depends on**: the files the site serves (the files of `assets/` that the site names, `public/`, the JS and CSS in `/assets/`), its Content-Security-Policy, its templates (every HTML file under `src/`), its public origin, and the version of Hermet. The build makes one value from them, and the page is cached under it: a deploy that changes a `<style>`, a Client Island's JS, an image the site names or a template renders the page again (a file of `assets/` that nothing names does not). It is one value for the whole site, so a change to CSS that the page does not use ends its entry too (which page uses which file is not followed).
  - The version of Hermet is its release number (the `version` of the `hermet-build` crate the site builds with), not a commit. A site that names Hermet at a tag, as `hermet new` writes it, gets another number with each release. A site that names Hermet by a path, a branch or a commit can build with two different Hermets under one number: the value stays the same, and HTML the earlier one rendered is still served. Raise the page's version when that HTML must not be shown any longer.
- **The page's version is the same.** The build does not see what the site's Rust does, so this part is the site's (the table below).
- **The page's seconds are the same** (`Cache::Ttl`, and `not_found_ttl`). After a deploy that changes one hour to five minutes, the entries made under the hour are not used.
- **The page's Server Islands have the same names.** The cached HTML holds the Islands' placeholders, and the build that answers fills them, so the HTML is used only by a build that wires placeholders of the same names (the page's and its layout's). A deploy after which the names differ (an Island added, removed or renamed, a layout whose Islands have other names) renders the page again, without the version being raised. Only the names are compared: a page moved to another layout that the site already had, with Islands of the same names, keeps its entry, and the older layout is shown until the seconds pass. Raise the version for it (the table below).
- **The seconds have not passed, and nothing purged the entry.** `Purge` removes an entry whichever deploy made it.

| The deploy changes | The page's version |
|---|---|
| The Rust that renders the page (`load`, the view, a function they call), so that its HTML changes | Raise it |
| The layout the page is in, when the names of the Server Islands stay the same (also for a page without any) | Raise it |
| Where the page's data comes from (another table, another database) | Raise it |
| A dependency whose output is in the HTML (a Markdown converter) | Raise it |
| The page's tags (`.tags`) or its canonical URL (`.canonical`): the older entry carries the older ones | Raise it |
| Hermet itself at another commit under the same release number (a site that names Hermet by a path, a branch or a commit) | Raise it |
| A form's handler, an API, a scheduled job, another page | Leave it |
| A Server Island of the page (its Rust, the data it reads) | Leave it: the Islands are not kept |
| A template, the CSS, a Client Island's JS, a file of `assets/` that the site names, a file in `public/`, the public origin, the release of Hermet (another release number) | Leave it: Hermet sees these |
| The names of the page's Server Islands (an Island added, removed or renamed; a layout whose Islands have other names) | Leave it: Hermet sees these |

**The seconds still decide how long an entry is used.** They count from the time the page was rendered, and a deploy neither extends nor shortens them: what the choice removes is the deploy as a second reason for an entry to end. With `Cache::Ttl` of one month and deploys in weeks 1, 2 and 5, an entry made on day 0 is used through the first two deploys and ends after a month; the entry made then is used through the third. So the seconds are, as before, how old a page may be shown. Each entry counts from its own render, so entries end at different times per page and per data center. To show changed data at once, purge the page, as without this choice.

**Which pages can choose it.** A public page that is cached with `.cache(Cache::Ttl(seconds))`, with or without Server Islands. Passing a page with `only_for` or `cloudflare_access`, with `.until_deploy()` or `Cache::None`, or one generated at build time to the manifest stops the Worker at startup with the reason (and the build of a site with static generation, whose render program walks the manifest).

**The Islands of a kept page are never kept.** What the cache holds is the page's shared HTML: what the Shared Renderer returns, with the Islands' placeholders and none of their content. The Islands run in the Gate at each request, in the build that answers, with the visitor's session, as on any other page. So a change to an Island shows at the deploy, and nothing of a visitor enters the cache. What a placeholder holds until its Island arrives, and what stays there when the Island returns `Ok(None)`, is part of the shared HTML: it is the same for everyone, and it can be from an earlier deploy.

A kept page's `load` and its templates run in the new build only when the page is rendered again. What must change at the deploy itself is not for a kept page.

**If the version is not raised** for such a change, there is no error, and the entries that exist can be used until their original end: the seconds count from the time each was rendered, not from the deploy. There are two ways to put it right. Raising the version and deploying again moves the page to a new cache key. `Purge` removes the entries that exist now.

Tested in `examples/keep-checks`: on `hermet dev` in CI (`tests/local.mjs`), with two versions of the Worker at once on `workerd` in CI (`tests/versions.mjs`), and on Cloudflare by deploying the site several times, each deploy changing one thing (see the [test account and cleanup instructions](examples/keep-checks/README.md) before running `tests/deploys.mjs`).

A shared layout (header, footer) is a component of your site, not a Hermet mechanism. Load returns only its own view, and a function of yours puts it in the layout with `.layout(layout)`. That function returns a whole document (the layout's template has `<head>…</head>` and then `<body>`): `.layout()` closes the page, so the `PageBody` it gives (`PageBody<Closed>`, written `PageBody`) is the page as it will be served. The layout's own Islands (the header) are written in the layout's template declaration, so every page put in it gets them.

```rust
// src/components/mod.rs (site code; a component rendered with the page)
pub trait PageView: Template { fn title(&self) -> String; }

pub struct Layout { title: String, main: PageMarkup }   // the page, from main.into_markup()
// layout.html's data-island="header" is filled by header::render
hermet::template!(Layout, "components/layout.html", islands { "header": header::render });

// .layout gives the view as a PageMain: read it with view(), render it with into_markup()
fn layout<V: PageView>(main: PageMain<V>) -> Layout {          // private
    Layout { title: main.view().title(), main: main.into_markup() }
}

// .layout wires the page's Islands (its view's islands { … }) and the layout's (the header)
pub fn framed<V: PageView + 'static, K, D>(body: PageBody<V, K, D>) -> PageBody<Closed, K, D> {
    body.layout(layout)
}

// A page whose template is a fragment with its own Island (the law sample's article: favorite)
hermet::template!(ArticleView, "pages/article.html", islands { "favorite": favorite::render });
pub fn page() -> PageBody { framed(PageBody::new(load)) }
```

A page that is the same for everyone can take its layout in the manifest, after `Page::at(…)`, with no `PageBody`:

```rust
// src/manifest.rs: the page's load, then the layout, then the cache
.page(Page::at("/about", pages::about::load).layout(layout).until_deploy())
.page(Page::at("/terms", pages::terms::load).layout(layout).prerender())   // generated at build time
```

- `layout` is the same function (`fn layout<V: PageView>(main: PageMain<V>) -> Layout`), and the Islands of the page's view and of the layout are wired as with `PageBody::layout`.
- The cache is chosen after it, as for any page: `.cache(…)`, `.until_deploy()`, `.prerender()` or `.prerender_each(paths)`.
- For a page generated at build time, this is the form that leaves the page out of the Worker (see [Rendering and serving HTML](#rendering-and-serving-html)). The same page written `Page::at(pattern, PageBody::bundled(load).layout(layout))` is generated the same, and stays in the Worker's Wasm as code nothing calls; `hermet build` warns and names the page.
- A page per member type (`context::MemberPage` or `context::BundledMemberPage`) is put in the layout the same way. `.layout(f)` comes before or after `.only_for(…)`, and the page and its layout are rendered once per member type: `Page::at("/account", pages::account::load).layout(layout).only_for([MEMBER]).cache(Cache::None)`.

```rust
// src/manifest.rs: the route, who may open it, and how long it is cached. The Islands stay with the pages and the layout
.page(Page::at("/products/{id}", product::load).cache(Cache::Ttl(300)))
.page(Page::at("/law/{slug}/{num}", article::page()).cache(Cache::Ttl(600)))
```

**`.map` or `.layout`.** Both turn what Load returned into a whole document with your function. They differ in whose Islands they wire:

| | Wires | Load may return |
|---|---|---|
| `.layout(f)` | the view's Islands **and** the document's (the layout's) | a template (`V: Template`) |
| `.map(f)` | only the document's (what `f` returns) | anything, plain data too (`PageBody::new(load).map(to_document)`) |

`.layout(f)` gives `f` the view as a `PageMain<V>`, which only Hermet makes: `main.view()` reads it and `main.into_markup()` renders it for the layout's main content. That is the only way to render a view that has Server Island placeholders into another template: `Markup::of` and `Markup::each` refuse a template with a `data-island` (it does not implement `EmbeddableTemplate`), because `Markup` keeps no type and the Islands would not be wired. So putting such a view in the layout with `.map` (where your function would call `Markup::of(&view)`) is a compile error at that call, naming the view's type (prototype, 2026-11-26; before, it compiled and the page returned 500 on its first render). Still check in a test that each Island's fragment arrives (count them; a 200 alone does not show it). The law sample's `tests/islands.mjs` does this.

**Where a mismatch is caught.** Within one template, `hermet::template!` checks the `islands { … }` block against the template at compile time (`hermet check --full`), with the file and line: a name with no placeholder (a misspelling), a placeholder with no entry, a placeholder written twice, a name written twice; a placeholder only inside `<template>` is not one. An entry is a render function's path (a closure is refused), and a function of the wrong type is reported at its entry. A page and its layout with a placeholder of the same name stop `hermet check --full` and `hermet build` (the check in `.layout`, made when the code is generated). A template with placeholders and no block does not compile either: the block is the only way to register a Server Island. One name registered twice on one page makes that page return 500: `.layout` stops a page and its layout with the same name at build time, but two documents composed one after the other (`.map(first).map(second)`) each add their own Islands, so the same name can still come twice. The Gate stops that page before the Shared Renderer is called and before any Island starts, after the access decision (a guest still gets the login page, a member not allowed 403); other pages are not affected (the shop's `/checks/island-twice`, local-checks build only). A template with placeholders given to `Markup::of` or `Markup::each` (including a view put in the layout with `.map`), or returned by a Server Island's render function, is a compile error at that call or entry (`hermet check --full`; the type has no `EmbeddableTemplate`). **No placeholder inside another** (2026-11-27): an Island's fragment replaces its placeholder's content, so a placeholder inside another would be lost whichever arrives first. Within a template the macro stops it (the file and the inner one's line). Across the page and its layout, the page's HTML is a `PageMarkup` (from `main.into_markup()`), which the macro accepts only in a layout document, outside its placeholders: `<header data-island="header">{main}</header>` does not compile, and neither does a fragment with a `PageMarkup` field (it could be embedded anywhere). Everything else is caught by the Shared Renderer entrypoint: it checks that the `data-island` attributes on start tags in the rendered HTML match the registered Islands one to one (the text `data-island="…"` inside body content does not count), and on a mismatch returns 500 and does not cache the response, so a page does not sit on "loading" forever.

**Whole document or fragment.** A view that is a whole document (`hermet::template!` made it from a template with `<head>…</head>` and then `<body>`) goes to `Page::at` as it is, as a `load` or a `PageBody`: the page is that document, with the Islands its template wires. A view that is a fragment, meant for the site's shared layout, is put into it on the page side with `.layout(layout)` (`framed(…)` above); a `PageBody` of a fragment passed to `Page::at` without it is a compile error that says so. So is a `.map(f)` whose `f` returns a fragment or `Markup` (not a page with its `<head>`), a `PageBody` whose `load` returns rendered `Markup`, and a site's own `impl PageDocument` (only Hermet implements it). (Until 2026-11-26 a whole document needed `.plain()` first; that method is gone.)

**A page whose view is a whole document can pass its `load` to `Page::at` as it is** (no `PageBody` at all); the Server Islands its template wires come with it. For example:

```rust
// src/pages/home.rs
pub struct HomeView { message: &'static str }
hermet::template!(HomeView, "pages/home.html");   // home.html has <head>…</head> and <body>: a whole document

pub async fn load() -> Result<HomeView> {
    Ok(HomeView { message: "Running on Hermet." })
}

// src/manifest.rs
.page(Page::at("/", home::load).until_deploy())
```

- **Argument**: one context value. It names the kind of page, and `ctx.` completes to what that page may read:

  | Context | The page | `ctx.` has |
  |---|---|---|
  | `context::Page` | the same for everyone | `params()`, `shared()` |
  | `context::BundledPage` | the same for everyone, from what is in the Worker alone | `params()` |
  | `context::MemberPage` | once per member type | `params()`, `shared()`, `member()` |
  | `context::BundledMemberPage` | once per member type, from what is in the Worker alone | `params()`, `member()` |

  ```rust
  use hermet::context;

  pub async fn load(ctx: context::Page) -> Result<Option<ProductView>> {
      let id = ctx.params().require("id")?;
      let product = catalog::find(ctx.shared(), id).await?;
      …
  }
  ```

  "Bundled" is what is built into the Worker and reads no store at a request. A page that reads `Shared` cannot be kept until the next deploy, and a page per member type needs `.only_for(…)` before the cache is chosen and cannot be generated at build time (the Gate has to see the member type of each request). So the context decides which caches a page can choose:

  | Context | `.cache(…)` | `.until_deploy()` | `.prerender()` |
  |---|---|---|---|
  | `context::Page` | yes | no | no |
  | `context::BundledPage` | yes | yes | yes |
  | `context::MemberPage` | yes | no | no |
  | `context::BundledMemberPage` | yes | yes | no (refused at startup) |

  No context has the session, a cookie or the query: the page's HTML is shared, and what is per visitor is a Server Island.

  A page in the site's layout takes a context the same way: `Page::at(pattern, load).layout(layout)`, for every context. A `PageBody` takes the same contexts: `PageBody::new` takes `context::Page`, `PageBody::bundled` `context::BundledPage`, `PageBody::per_member` `context::MemberPage`, and `PageBody::per_member_bundled` `context::BundledMemberPage`.

  A page that needs none of it is written without an argument, `async fn load() -> Result<View>` (the page above), and goes to `Page::at`. It is a bundled page: it can choose every cache in the table. The request, the session and `Deps` cannot be taken.
- **A closure in place of the function**: write the kind of page on the path, as the first argument of `Page::at`. The kind gives the closure its context, so `ctx` needs no type:

  ```rust
  use hermet::{bundled, per_member, shared, Cache, Page};

  .page(Page::at(shared("/products/{id}"), |ctx| async move {
      let product = catalog::find(ctx.shared(), ctx.params().require("id")?).await?;
      Ok(product.map(ProductView::of))
  }).cache(Cache::Ttl(300)))
  .page(Page::at(bundled("/about/{topic}"), |ctx| async move { about::view(ctx.params().require("topic")?) }).until_deploy())
  .page(Page::at(per_member("/dashboard"), |ctx| async move {
      dashboard::view(ctx.shared(), ctx.member()).await
  }).only_for([EDITOR]).cache(Cache::Ttl(60)))
  ```

  | On the path | `ctx` is |
  |---|---|
  | `shared("/x")` | `context::Page` |
  | `bundled("/x")` | `context::BundledPage` |
  | `per_member("/x")` | `context::MemberPage` |
  | `per_member_bundled("/x")` | `context::BundledMemberPage` |

  What a page may read and which caches it can choose are the same as for a function with that context, and so is what does not compile. `per_member(…)` says that the HTML is rendered once per member type; who may open the page is `.only_for(…)`, as for every page. A named function goes with the path alone, `Page::at("/products/{id}", product::load)`, since its argument says the kind. So do a `load()` without arguments, `hermet::html!(…)` and a `PageBody`, whose closures need no type either (`PageBody::new(|ctx| async move { … })`). If the compiler says `type annotations needed` at `|ctx|`, the kind is missing on the path.

  `site.routes()` gives the same four with the site's language type, so a page reads `ctx.locale()` with no type written. It works on a site in one language too. With `site.routes()`, adding languages requires no changes to closure parameter types. Pages are available in every declared language by default. Use `.only_in(…)` or `.unlocalized()` to control language availability per route ([Languages of a site](#languages-of-a-site)):

  ```rust
  let site = App::new(hermet::generated!());                          // with languages: .locales::<Lang>()
  let routes = site.routes();
  site.page(Page::at(routes.shared("/products"), |ctx| async move { … }).cache(Cache::Ttl(300)))
  ```
- **Return value**: `Result<View>`, or `Result<Option<View>>` where `None` is a 404.
- **The view must be a whole document.** `hermet::template!` marks a template that has `<head>…</head>` and then `<body>` (outside comments, `<template>`, `<style>`, `<script>` and attribute values) as a `DocumentTemplate`, and choosing the cache (`.cache()`, `.until_deploy()`, `.prerender()`) asks for one. A fragment meant for a shared layout, or a `load` that returns `Markup`, does not compile: put that page in the layout, with `.layout(layout)` after `Page::at(pattern, load)` or with a `PageBody` (`framed(PageBody::new(load))` in the samples, which uses `.layout`). This is decided by the template alone, so it holds on a site with no JS or CSS too.
- **Server Islands** come with the view: its template's `islands { … }` (the product page above), never the manifest. A template with placeholders must have the block (there is no other way to register a Server Island, since 2026-11-27).

**A page made of an HTML file alone** (`hermet::html!`). A page whose HTML takes no value (an about page, the terms, a privacy policy) needs no type and no `load`. Name the file in the manifest, as the second argument of `Page::at`:

```rust
// src/manifest.rs
// about.html has only the content: it goes in the site's layout
.page(Page::at("/about", hermet::html!("pages/about.html")).layout(layout).prerender())
// terms.html is a whole document (<!doctype html> … </html>): no layout
.page(Page::at("/terms", hermet::html!("pages/terms.html")).prerender())
```

- **The file** is named by its path relative to `src/` and is read, checked and bound as `hermet::template!` does it. Its local classes are scoped and its `<style>` goes to the site's CSS, `{hermet:head}` gets the tags that load the site's CSS and JS, and the element of a Client Island works as in any page. The same file can be named at two paths, and bound to a type with `hermet::template!` as well.
- **What follows `Page::at(…)`** is what follows a page given as a `load`, because the macro gives `Page::at` one: `.layout(layout)` for a file that has only the content (a fragment without it does not compile), then `.cache(…)`, `.until_deploy()`, `.prerender()` or `.prerender_each(paths)`. A page rendered on request can be for members only (`.until_deploy().only_for(…)`). A page generated at build time is not in the Worker.
- **No value and no Server Island.** A `{field}` or a `data-island` placeholder (outside `<template>`) stops the build with the file and line, and says to write a type and a `load`. A component cannot be placed in the file by a field either; what every page shares (a header, a footer) comes from the layout.
- **The layout gets a view without a type of yours**, so a layout function that asks the view for something (`fn layout<V: PageView>(…)` above, for the title) does not take it. Give the layout what it needs from the manifest, with a function that returns the layout function, or a closure:

  ```rust
  // src/components/mod.rs
  pub fn titled<V: Template>(title: &'static str) -> impl Fn(PageMain<V>) -> Layout {
      move |main| Layout { title: title.to_string(), main: main.into_markup() }
  }

  // src/manifest.rs
  .page(Page::at("/about", hermet::html!("pages/about.html")).layout(titled("About")).prerender())
  ```

- **Why the file is rendered, and not copied as it is.** The build still has work on it: it puts the tags that load the site's CSS and JS where `{hermet:head}` is, scopes the classes of the file's `<style>`, writes the page's Content Security Policy to its headers, and runs the checks every template gets. That is also why `public/` takes no HTML file: no page is served that these did not pass.

### Writing a component

A plain component (a badge, a card, one row of a list) is an HTML file, a Rust type bound to it, and a `Markup` field in what uses it. Added to the site that `hermet new` makes:

```html
<!-- src/components/badge.html (a new file) -->
<span class="badge" data-kind="{kind}">{label}</span>

<!-- src/pages/home.html (the whole file) -->
<h1>Hello, {name}!</h1>
<p>{badge} My first component.</p>
```

```rust
// src/components/mod.rs (added at the end; the new site has this file, and `pub mod components;` in src/lib.rs)
pub struct Badge {
    pub kind: &'static str,
    pub label: &'static str,
}
hermet::template!(Badge, "components/badge.html");
```

```rust
// src/pages/home.rs (the whole file: what the new site has, with the badge)
use hermet::{context, Markup, Result};

use crate::components::Badge;

pub struct HomeView {
    name: &'static str,
    badge: Markup,
}
hermet::template!(HomeView, "pages/home.html");

pub async fn load(_ctx: context::BundledPage) -> Result<Option<HomeView>> {
    Ok(Some(HomeView {
        name: "Hermet",
        badge: Markup::of(&Badge { kind: "new", label: "New" }),
    }))
}
```

- The type and its `template!` line are in `src/components/mod.rs`, not in a `badge.rs`. `hermet::template!` works in any `.rs`, and the recommendation is that a component that only fills values gets no `.rs` of its own: a `.rs` beside an HTML file then means that the component has work of its own (see "Where a part lives" in [Writing a site](#writing-a-site)).
- The page's Load makes the component's `Markup` and puts it in a field of the page's type. A list is the same with `Markup::each` in Load (`rows: Markup::each(items.map(|item| Row { … }))`), and a choice is an `if` or a `match` in Load with `Markup::of` on each side. The guide has a whole `home.rs` for each.
- `Markup` is a fragment that a template has rendered: the text in its fields was escaped then, and it goes into the page without a second pass. `Markup::each` renders a list: a `Vec`, an iterator, or an `Option` for "none or one". The items can be references (`Markup::each(&rows)`), and a reference to a template with a `data-island` placeholder is refused like the template itself. `Markup::of` renders one component. Neither takes a template with a `data-island` placeholder, or a whole document (see [Templates](#templates)).
- The component's CSS goes in a `<style>` in the same file, and is scoped to that file (see [Styles (CSS)](#styles-css)). Where the file goes is under "Where a part lives" in [Writing a site](#writing-a-site).
- A component becomes a [Client Island](#client-islands) when its file is in `src/components/` (a `<script>` is not allowed under `src/pages/`), its HTML renders a custom element, and one `<script type="module">` in the same file registers that element with `customElements.define`. It still goes into the page with `Markup::of`, as `BuyForm` of the shop sample.
- A function wired in a template's `islands { … }` makes a [Server Island](#server-islands), and that function usually returns a plain component rendered with `Markup::of`.
- The guide goes through this step by step, with the messages the build prints for the usual mistakes: [Writing a component](https://hermet.build/guide/components).

### Templates

Only Hermet can implement the types that may be interpolated into a template (`TextValue`, `AttrValue`). Convert your own types to `String` or a number before putting them in a view field. (If sites could implement these traits, they could interpolate unescaped values.)

Templates are HTML files. `{field}` interpolates a field of the view type.

- A field placeholder is a `{`, then a name made of lowercase letters, digits and `_` (not starting with a digit), then `}`, with nothing else between the braces: `{title}`, `{item_count}`. One more form is reserved: `{hermet:head}`, where Hermet's `<script>` and `<style>` go. Anything else in braces is plain text and is left as it is: `{}`, `{ message }` (spaces), `{Load}` (an uppercase letter), `App {` at the end of a line. So Rust or JSON shown in a `<pre>` mostly needs nothing. To show a literal `{load}` (or a literal `{hermet:head}`), write the opening brace as a character reference: `&#123;load}`. Left as `{load}`, it is read as a field, and a name the view type does not have fails the build. The content of `<script>` and `<style>` is never read for placeholders.
- You can interpolate only into element content and quoted attribute values.
- HTML comments must not contain `<script>`, `<style>`, or `<template>` tags (so that Hermet and the browser never parse the file differently). For the same reason, the comments a browser ends early are refused: `<!-->`, `<!--->`, and a comment with `--!>` in it.
- You cannot interpolate directly after `<` or `&`. `<xmp>`, `<iframe>`, `<noembed>`, `<noframes>`, `<plaintext>`, `<!…>` (other than `<!DOCTYPE>` and comments), `<?…>`, and attributes on end tags are not allowed either. Browsers parse all of these differently from Hermet (found by fuzzing and differential testing against browsers; see [Tests](#tests)).
- `<title>` and `<textarea>` must not contain `<`. Values interpolated into them are escaped like attribute values (`Markup` and `TrustedHtml` cannot be interpolated there). `<noscript>` is not allowed.
- `<script>` and `<style>` must be written in the ordinary form with an end tag (`<script/>` or a missing end tag is an error). `<script>` is not allowed inside `<template>`.
- Create templates only with `hermet::template!`. A hand-written `impl Template` fails the build.
- `href` and `src` accept only the validated `Url` type (as do `xlink:href`, `action`, `formaction`, `poster`, `cite`, `data`, and `ping`). The whole attribute value must be a single `{field}`.
- A `Url` is made three ways: `Url::local("/products/1")` (a path on the same site), `Url::https("https://example.com/")` (another site), and `Url::fragment("install")` (`#install`, a place on the same page: a table of contents, a "skip to the content" link, a link to a footnote). The name of a fragment is the `id` of the element as it is written there (Hermet encodes `%` and `:~:` in the link, which a browser would read as something else than the `id`); whitespace, control characters, `"` `'` `<` `>` `&` `` ` `` and the characters that change the direction of text are refused. A fragment is for links: `Page::canonical` writes nothing for it and `Purge::Page` refuses it.
- `srcset` of `<img>` and `<source>` takes one `{field}` of type `SrcsetUrl` for the URL of each candidate, and the descriptor is text: `srcset="{small} 640w, {large} 1280w"` ([Images in several sizes](#images-in-several-sizes-srcset)). The list of an [image route](#images-at-several-widths-app-images) is one `{field}` of type `Srcset`, which is the whole value: `srcset="{photo_srcset}"`.
- You cannot interpolate into `imagesrcset` (a URL list) or into a `<meta>` with `http-equiv` (literal values are fine). A `<meta>` with `name`, such as `<meta name="description" content="{desc}">`, accepts interpolation.
- SVG animation elements (`<set>`, `<animate>`, `<animateMotion>`, `<animateTransform>`) can change attributes such as link targets, so none of their attributes accept interpolation. Animations with literal values are fine.
- Event-handler attributes such as `onclick`, and the `style` attribute, are not allowed.
  - The page's CSP allows styles by hash, and an attribute cannot have one. What to write instead of a per-element `style="…"`:
    - A value that follows from the position: a rule by position, such as `li:nth-child(3) { animation-delay: .3s }`, in place of `style="--i:3"`.
    - A value from a small set: an attribute the CSS selects on, such as `<i data-at="90">` with `[data-at="90"] { width: 90% }`, in place of `style="--at:90"`. A `data-…` attribute takes a `{field}` like any other quoted attribute value.
    - A value that changes while the page is open: a Client Island sets the property, `element.style.width = "90%"` (or `element.style.setProperty("--at", "90")`). The CSP blocks the attribute, not properties set through `element.style`; `element.setAttribute("style", …)` is blocked like the attribute in the HTML (checked in Chromium on 2026-11-30 under a hash-only `style-src`).
- **Branches and loops are Rust; a template only fills values.** The server renders the page either way, so the question is only where the decision is written, and Rust already has `match`, `if / else` and iterators, checked by the compiler. An element-level `if` in templates was built and taken out again (2026-11-28, `8fc6a45` and `4ede753`). Writing one screen both ways showed: the Rust did not get shorter; "shown" and "not shown" became two `bool` fields that can both be true or both false, and the side not shown still needed an empty value, where a `match` picks exactly one and the compiler finds a missing case; "none or one" had two ways to be written; and each further need (`else`, a value that may be absent) would have grown a second language beside Rust. What templates cost instead is small files, which the folders above keep with their owner.
- Loops (`Markup::each(...)`) and embedding another template (`Markup::of(...)`) are done in Rust. Neither takes a template with a `data-island` placeholder, or a whole document: placeholders belong to a page's or a layout's template, which wires them (see [Pages](#pages)). A placeholder cannot be inside another.

**Why templates are `.html` files bound with `hermet::template!`.**

- Editors and GitHub treat them as HTML: highlighting, Emmet, and highlighting inside `<style>` and `<script>` work without a plugin.
- Templates use plain HTML with `{field}` and `{hermet:head}` placeholders. There are no `if` or `for` expressions. Templates live under `src/`; what is served is written to `.hermet/public/`.
- `hermet::template!(View, "pages/home.html", …)` turns the file into `&'static str` pieces and `self.field` references at compile time, so a misspelled field or a non-`Url` value in `href` is a compile error and no template engine ships in the Wasm. It uses `include_str!`, so editing the HTML triggers a rebuild. The macro uses only the standard `proc_macro`; the HTML is parsed by Hermet's own `hermet-syntax`.
- The path relative to `src/` (`"pages/home.html"`) is hashed with the same string by the macro (HTML) and the build (CSS), so the CSS scope names always match. One `.rs` can bind several `.html` files.
- The macro generates escaping for each field's type and position. A template with `<head>` and `</head>` followed by a `<body>` start tag also implements `DocumentTemplate`, which is how registering a page tells a whole document from a fragment. Hand-written `Template` and `DocumentTemplate` impls stop the build.

### Styles (CSS)

**The CSS written in a component or a page is scoped to that file.** Write styles in a `<style>` element in the HTML of the page or component they belong to, with plain class names: the build makes those classes apply to that file only, and nothing is written to ask for it. Put site-wide styles (resets, element rules, classes used by two or more files, color variables) in `src/global.css`. The guide has the same in a chapter of its own, with an example and the messages of the build: [Styles (CSS)](https://hermet.build/guide/styles).

```html
<!-- components/counter.html -->
<x-counter class="counter" name="qty">
  <button type="button" data-step="-1">−</button>
  <output>1</output>
  <button type="button" data-step="1">+</button>
</x-counter>
<style>
  .counter { display: inline-flex; gap: 8px; }
  .counter button { width: 2em; }
</style>
```

- The build merges every `<style>` and `global.css` into one stylesheet, emitted as a single `<style>` in `{hermet:head}`. However many times a component is rendered, its CSS appears once.
- **One file in place of the `<style>`: `[package.metadata.hermet] css = "external"`** in Cargo.toml (default `"inline"`). The same stylesheet goes into a content-hashed file, `/assets/site.<hash>.css`, and `{hermet:head}` links to it (`<link rel="stylesheet">` with the file's `integrity`). `'self'` is added to `style-src` in the CSP, in place of the stylesheet's hash.
  - It is for a site with many generated pages. With the `<style>`, every generated file carries the whole stylesheet: on a test site of 468 generated pages with 18 KB of CSS, the pages were 19.7 MB with it and 11.1 MB with the file. A site's Service Worker then stores the CSS once, as a file the pages name, not once per page.
  - The cost: on a first visit the first paint waits for one more file. For pages the Worker renders and caches, the `<style>` saves that request, which is why it is the default.
  - Nothing in the CSS changes meaning in a file. The only `url(…)` a site's CSS can have is a file in `assets/` (an image, or a font in `@font-face`), which the build has rewritten to the file's served path (`/static/…`), not a path relative to the page.
  - With `font_css` (below), which decides whether the `@font-face` rules are split off: with `"inline"` they stay in the stylesheet, so they are in `/assets/site.<hash>.css`; with `"external"` or `"deferred"` they are in their own file as before, and the page links to both.
  - In a render package of its own the setting goes in that package's Cargo.toml, as its templates and CSS are there; the render program writes the file with the pages. The check site `examples/search` is built this way.
- **Splitting per-template CSS (opt-in): `[package.metadata.hermet] css = "split"`** in Cargo.toml. Emits a shared base stylesheet `/assets/site.<hash>.css` (`@layer` order, `src/global.css`, and all `@keyframes` rules so cross-file animations always resolve) plus one `/assets/style-<slug>.<hash>.css` per template with scoped rules. Each page links only the scoped stylesheets whose local classes appear in that page's HTML (pruned at render time or after `assemble` for static generation), and streamed Server Island fragments prepend any missing scoped stylesheets not already linked in `<head>`.
  - **Trade-off**: editing a component's `<style>` leaves `/assets/site.<hash>.css` cached and avoids sending unused template CSS on a single page, in exchange for extra render-blocking stylesheet requests per page, new sheets fetched when navigating between pages, and `page_styles` metadata in the Worker's Wasm. Prefer `"external"` when total template CSS is small (a few KB compressed); use `"split"` when per-page or per-component CSS is large enough to outweigh the extra requests.
- **Scoped means the class names.** Classes defined in a file's own CSS (local classes) are renamed per file, for example to `counter_1a2b3c`. The `class` attributes in the HTML are renamed to match, so they never collide with `.counter` in another file. Classes in `global.css` keep their names.
  - Every class that a file's CSS names is a local class of that file. A file uses a class of `global.css` in its `class` attributes, and its CSS does not name that class.
  - A rule can reach inside a component rendered inside: `.card p { … }` in `card.html` also applies to a `<p>` of a component the card holds. To style only the card's own elements, give them a class or select a child with `>`.
- The cascade order is `@layer global, layout, components, pages`. When normal declarations (without `!important`) set the same property on the same element, component and page rules beat `global.css` regardless of specificity, and page rules beat component rules. `layout` is a file directly in `src/components/` whose name starts with `layout`; `pages` is the files under `src/pages/`; `components` is every other file under `src/components/`. `!important` is allowed only in `global.css`, where it beats every component and page rule (with layers, `!important` reverses the order).
- Express state with `data-*` or `aria-*` and select on the attribute in CSS (`[data-open]`). Do not toggle classes from JS; the build renames them, so the selector would not match.
- `@media`, `@supports`, `@container` and `@starting-style` are allowed in a file's CSS. The rules inside are read as the rules outside them, so their local classes are renamed: a component can change with the size of its container (`@container (min-width: 30em) { .card b { … } }`). `@supports` tests a property, not `selector(…)`. A container name and an `@keyframes` name are not renamed.
- `:not(…)` and `:has(…)` are allowed: `.menu:not([data-open])`, `.row:not(:first-child)`, `.card:has(> img)`. They only narrow what a rule matches, so they do not count as the local class of the first part, and a class inside them is a local class. Inside `:not()` write one part with no combinator; neither takes another `:not()` or `:has()` inside. Pseudo-classes for forms, popovers and custom elements are read too (`:user-invalid`, `:popover-open`, `:modal`, `:state(open)`, `::part(name)`, `::file-selector-button`).
- `:is(…)` and `:where(…)` are allowed in two places.
  - On a part of the file: `.card:is(.big, .small)`, `.row:where([data-open], :hover)`, `.card :is(h2, h3)`. As `:not()`, they only narrow what the part matches: they do not count as the local class of the first part, a class inside is a local class, and each alternative is one part with no combinator and no pseudo-element (CSS does not take one there: write `.card:is(.big)::before`). They do not go inside `:not()`, `:has()` or each other.
  - Alone as the first part, as a condition on the page (next point): `:where(html.dark, body.dark) .card { … }`.
- **A condition on the page** starts a rule with `html`, `body` or `:root`: `html.dark .card { … }`, `body[data-wide] > .card { … }`, `:where(html.dark, body.dark) .card { … }`, `:is(:root[data-theme="dark"]) .card { … }`. This keeps a component's styles for a theme in the component.
  - The condition is `html`, `body` or `:root` with classes and attributes and nothing else (no other element, no pseudo-class), written plainly or as the alternatives of one `:is()` or `:where()`. One condition in a rule, followed by a space or `>`.
  - The classes there are the page's (`dark`, set on `<html>`), so they are not renamed and are not local classes of the file. A name cannot be both in one file: `html.dark .card` beside `.dark { … }` stops the build, since the file's own `dark` is renamed and the condition would never match.
  - The part after the condition is the rule's first part and must have a local class of the file (`html.dark p` is refused), so the rule still applies to this file's elements only.
  - A file that is a whole document can have the class on its own `<html>` or `<body>` (`<html class="shell">` in the layout). There the class is the file's own: `html.shell .card`, `html.shell p` and `.shell { … }` are read as any selector that starts from a local class, and `shell` is renamed in the HTML and in every rule. A class the file does not put there (`dark`, set by a script) is still the page's.
- A `<style>` inside Declarative Shadow DOM (`<template shadowrootmode>`) is left as is.
- `::highlight(name)` (CSS Custom Highlight API) is allowed in component CSS and in `global.css`. The name must match the one registered in `CSS.highlights` from JS, so it is not renamed like a local class. The parentheses take a single name. This lets you show highlights without rewriting the body HTML.

The build fails on:

- A selector whose first part (before the first space or `>`) has no class from the same file: `p.note` and `.note b` are accepted, `p .note` is not (`button { … }` belongs in `global.css`). After a condition on the page, this is the part that follows it
- A class that appears in the CSS but in no `class` attribute in the same file
- A local class with the same name as a class in `global.css`, or duplicate `@keyframes` names within the site
- Attribute selectors on `class` (`[class~="x"]`)
- ID selectors
- A sibling combinator (`+`, `~`) before an element without a class from the same file: `.row + .row` is accepted, `.note + p` is not (the element beside a component can belong to the template around it)
- A pseudo-class or pseudo-element the build does not know (so a typo is found)
- CSS nesting
- `url(…)` for anything but an image in `assets/` (see [Static files](#static-files-images-and-fonts)): another site, `data:`, a path that starts with `/`, a URL without quotes
- At-rules other than `@media`, `@supports`, `@container`, `@starting-style` and `@keyframes`: the ones for the whole site (`@font-face`, `@property`) go in `global.css`

### Static files (images and fonts)

The images and fonts of the site go in its `assets/` directory, and the ones that the site names are served from the same site (Cloudflare Static Assets).

```
assets/
  fonts/serif-0.woff2
  img/logo.png
```

- **Naming a file is what publishes it.** The build publishes the files named by `hermet::asset_url!("…")` in Rust or by `url("…")` in the site's CSS, and no other file of `assets/`: the source of a drawing or a photo not used yet can stay beside the finished image. There is nothing to configure, and a file that nothing names is not an error. `hermet check --full` lists the files that nothing names. On a site with static generation, it lists the files that the Worker's code and the CSS do not name, and it cannot tell which of them the render program names, because it does not run that program: do not delete a file because it is in that list. `hermet build` does run it, and what it published is in `.hermet/public/static/`.
  - What counts is what the compiler compiles, not what runs. `asset_url!` in a function that is never called can publish its file too, and Hermet does not promise to leave it out. Code taken out by `cfg`, and a comment, publish nothing.
  - An `asset_url!` in code that only the render program of static generation compiles (`#[cfg(not(target_arch = "wasm32"))]`) publishes its file when the program reaches it.
- **Only for files that are public without authentication.** A request that matches a file is answered without going through the Gate, so do not name a members-only image or a private document.
- Only images (png, jpg, webp, avif, gif, ico, svg) and fonts (woff2, woff) can be named. Anything that could act as a document on the same site, such as HTML, fails the build.
- An SVG opened directly by URL is a document in which scripts can run on the site's origin (they do not run when the SVG is loaded through `<img>` or as a favicon). For that reason, when a site serves SVGs, Hermet adds one rule for them to `_headers`. SVGs of `assets/` get the rule at build time; SVGs that static generation places in the site (such as `/favicon.svg`) get it when the output is applied. You do not write anything.
  ```
  /*.svg
    Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; sandbox
    X-Content-Type-Options: nosniff
  ```
  - With this rule, scripts (`<script>`, `onload=`, and so on) do not run even when the SVG is opened directly, and the document is isolated from the site's origin. `<style>` elements and `style` attributes inside the SVG still work.
  - Use a lowercase `.svg` extension (rule URLs are case-sensitive).
  - SVGs of `assets/` are served with content-hashed names like every other static file. To serve one at a fixed URL such as `/favicon.svg`, put it in `public/` ([Files at a fixed URL](#files-at-a-fixed-url-public)).
  - If you add your own rules to `_headers`, do not remove these two headers (`! Content-Security-Policy`) or set `X-Content-Type-Options` to another value in a rule that matches SVGs. The public-directory check (`hermet-check-public`, `hermet deploy`, including `--no-build`) verifies that the restriction applies to every SVG and stops if it does not (`public.svg`).
  - If you produce the output without Hermet's build or static generation, add the rule above yourself.
  - The verification record and the exact rules of the check are in [docs/verification.md](docs/verification.md#svg-rules).
- A named file cannot be a symbolic link or be in one (including `assets/` itself), because a link could expose a file outside `assets/` without authentication. The build fails.
- The build writes each named file to `.hermet/public/` under a content-hashed name and has it cached for one year (`immutable`). Hermet serves `.hermet/public` itself (the configuration need not, and may not, name it).
- In templates, use `hermet::asset_url!("img/logo.png")`. It returns the content-hashed `Url` (`/static/img/logo.<hash>.png`), and a missing file is a compile error. Write it in the site's own package, in a `.rs` file under `src/`.
- In CSS, name a file by its path relative to `assets/`, in quotes. The build checks that the file is there and rewrites the path to the served one.
  - A font: only inside a top-level `@font-face` in `global.css`, for example `url("fonts/serif-0.woff2")`.
  - An image: anywhere else, in the CSS of a component or a page and in `global.css`, for example `background: url("img/pattern.png")`.
  - Any other `url()` stops the build: another site, `data:`, a path that starts with `/`, a URL without quotes.
- If the site names images, the CSP gets `img-src 'self'`; if it names fonts, `font-src 'self'`. Images and fonts from other sites cannot be loaded. What counts is what the compiler compiles, as for publishing: a file that nothing names, or an `asset_url!` in a comment, does not change the policy.
- Choose where the `@font-face` CSS goes with `[package.metadata.hermet] font_css` in Cargo.toml. Japanese fonts are split into many files, each with its own character range, so the CSS for one typeface approaches 100 KB (measured in `examples/law`).
  - `"inline"` (default): included in each page's `<style>` with the rest of the CSS, so it is sent with every HTML response.
  - `"external"`: only the `@font-face` rules go into a content-hashed `/static/fonts.<hash>.css`, which browsers cache for a long time. It is loaded with `<link rel="stylesheet">`, so on a first visit the first paint waits for this file. `'self'` is added to `style-src` in the CSP.
  - `"deferred"`: the same file as `external`, loaded without blocking rendering (fetched with `<link rel="preload">`, then a small script allowed by hash adds the stylesheet; without JS, a `<link>` inside `<noscript>` is used). With `font-display: swap`, text is shown in a system font until the web font arrives. In a site where Hermet emits no JS, this loads the same way as `external`.
- A page opened just before a deploy may request a file from the previous version and get a 404. For a font, the text is shown in a system font, and reloading fixes it.

#### `static/`, the older directory

Before 0.16.0 these files went in `static/`, and `hermet::static_url!` gave their URLs. **Both are deprecated and will be removed in Hermet 1.0.0.** They work as before in every 0.x version, and **every** file of `static/` is published, whether or not something names it.

- **When a site has both directories, `static/` is used and `assets/` is not**: nothing of `assets/` is published, `url("…")` in CSS reads `static/`, and `hermet::asset_url!` stops the build. A site that already keeps files of its own in a directory named `assets/` publishes none of them by updating Hermet. This is so with or without `static/`, because nothing in the site names them.
- `hermet check`, `hermet build`, `hermet deploy` and `hermet update` say once that `static/` is deprecated (`static.deprecated`), and `hermet dev` says it when it starts. It is a warning, by the directory: also when only the CSS uses it.

To move a site:

1. If the site already has an `assets/` directory, look at what is in it, and move what is not for the site to a directory of another name.
2. Rename `static/` to `assets/`.
3. Replace `static_url!` with `asset_url!`. `url("…")` in CSS stays as it is.
4. Run `hermet check --full`. It lists the files of `assets/` that nothing names, which are no longer published (with static generation, the list can have files that the render program names, which are published). If one is used by its URL from outside the site, put it in `public/` ([Files at a fixed URL](#files-at-a-fixed-url-public)).

The URLs do not change: a file keeps `/static/<name>.<hash>.<extension>`.

#### Images in several sizes (`srcset`)

A template can offer one image in several sizes or formats, and the browser fetches the one that fits its screen. Each file is in `assets/`, and its URL goes in a field of type `SrcsetUrl`:

```rust
pub struct Header {
    pub logo_1x: SrcsetUrl,
    pub logo_2x: SrcsetUrl,
}
hermet::template!(Header, "components/header.html");

Header {
    logo_1x: SrcsetUrl::new(hermet::asset_url!("img/logo.png"))?,
    logo_2x: SrcsetUrl::new(hermet::asset_url!("img/logo-2x.png"))?,
}
```

```html
<img src="{logo_1x}" srcset="{logo_1x} 1x, {logo_2x} 2x" width="141" height="40" alt="Hermet">
```

- Put a file for each size in `assets/`. To have the sizes made from one file, or from a photo a visitor sent, use [an image route](#images-at-several-widths-app-images).
- For an image whose width follows the page, write the width of each file, and how wide the image is shown in `sizes`: `srcset="{small} 640w, {large} 1280w" sizes="100vw"`. For formats, use `<picture>` with `<source type="image/avif" srcset="{avif}">`.
- Each candidate is one `{field}` and then an optional descriptor written as text: a pixel density (`2x`) or a width (`640w`). The template does not compile when a list mixes the two, has a descriptor twice (no descriptor is `1x`), or mixes fields with URLs written as text. A `srcset` without any field is left as it is written.
- `SrcsetUrl::new` takes any `Url` and returns an error when it contains ASCII whitespace or a comma, which separate the candidates of a list. The URL is refused and not encoded, because a server may answer `%2C` with another file than `,`. With `?` in a page's Load, the page is answered 500 and not cached, and static generation stops. A URL of `hermet::asset_url!` has neither character.
- A `SrcsetUrl` can also fill `src` and the other attributes that take a `Url`.

### Images at several widths (`App::images`)

A site has one large photo, and each browser gets it at a width that fits its screen, as AVIF or WebP where the browser takes it. [Cloudflare Images](https://developers.cloudflare.com/images/optimization/binding/) makes each image when it is first asked for, and the result is kept in Workers Cache. The originals are in an R2 bucket, or among the public files of `assets/`.

```rust
// cloudflare.rs
pub const IMAGES: Images = Images::binding("IMAGES");
pub const PHOTOS: R2 = R2::binding("PHOTOS");

Worker::new("my-site")
    .compatibility_date("2026-11-13")
    .env(IMAGES, bindings::images())
    .env(PHOTOS, bindings::r2().name("my-site-photos"))
```

```rust
// src/images.rs: the route, written once (hermet::bindings!() gives bindings::IMAGES)
pub const PHOTOS: ImageRoute = ImageRoute::r2("/photos", bindings::IMAGES, bindings::PHOTOS)
    .widths(&[400, 800, 1600])
    .cache(Cache::Ttl(86400));

// Manifest
.shared_r2(PHOTOS, "photos/")
.images(images::PHOTOS)

// A page: `key` is the R2 key the file was stored under
PhotoView {
    photo: images::PHOTOS.src(&key)?,              // Url: the largest width
    photo_srcset: images::PHOTOS.srcset(&key)?,    // Srcset: every declared width
}
```

```html
<img src="{photo}" srcset="{photo_srcset}" sizes="(max-width: 600px) 100vw, 600px" alt="{caption}">
```

The page then has `srcset="/photos/400/photos/abc.jpg 400w, /photos/800/photos/abc.jpg 800w, …"`.

- **The widths are in one place**, in ascending order, from 1 to 12000 pixels. They make the `srcset`, and only they are answered: another width is a 404, so nobody can have images made at widths you did not choose. Widths that are missing or out of order do not compile.
- **Each image has the width that was declared**, and the height follows the proportions of the original. An original that is narrower than a declared width is enlarged to it, in the same proportions.
- **`sizes` is yours to write**: how wide the image is shown in your layout. The browser chooses from it and from `srcset`.
- **The format follows the browser's `Accept` header**: AVIF, then WebP, then the format for everyone else, which is JPEG for an original stored as JPEG and PNG for the others. Transparency is kept (a browser that takes JPEG alone gets 406 for an original that is not JPEG). The quality is 80. An animated original gives a still image. The image is turned the way the camera wrote. Of the rest that is in the file (EXIF), only the copyright is kept: where a photo was taken and the camera are not in the image.
- **An original is at most 20 MB** (20,000,000 bytes) and 100 million pixels: PNG, JPEG, WebP or GIF. Give `Form::upload` a limit under that. Other formats, such as HEIC, are not promised. A very tall original can fail at a large width with a 500: WebP has at most 16,383 pixels on a side.
- **The cache is chosen like a page's**: a time, or until the next deploy. A deploy starts with an empty cache. A browser keeps an image for an hour at most.

**What is public** is different for the two places the originals can be in.

| | `ImageRoute::r2(…)` | `ImageRoute::assets(…)` |
|---|---|---|
| An original is named by | its key, a `&str` | its URL, `hermet::asset_url!("img/harbor.jpg")` |
| The original itself | not public | public at its own URL, like every file of `assets/` |
| The images made from it | public, for the keys under a location declared with `App::shared_r2` | public |
| A new version of an image | give it a new key, or purge the old one: `ctx.purge([images::PHOTOS.purge(&key)?])` | the build gives the file a new URL |

- Everyone who has the URL can see the images of an R2 original. A key of `random_name()` cannot be guessed, but there is no check of who asks. Do not put a photo that only some may see under that location.
- A key outside `App::shared_r2` is a 404, like one that is not there.
- **For `assets/`, remove what should not be public before you put the file there**: an original from a camera is served with everything in it. The assets binding has to be declared:

```rust
// cloudflare.rs
.env("ASSETS", bindings::assets())

// src/images.rs
pub const PICTURES: ImageRoute<Url> =
    ImageRoute::assets("/pictures", bindings::IMAGES, bindings::ASSETS)
        .widths(&[640, 1280])
        .cache(Cache::Ttl(86400))
        .fallback_to_original();

// A page
let harbor = hermet::asset_url!("img/harbor.jpg");
picture: images::PICTURES.src(&harbor)?,
picture_srcset: images::PICTURES.srcset(&harbor)?,
```

**When an image cannot be made**, the answer is an error, and the reason is in the log. `.fallback_to_original()` sends the original in place of two of them. Write it only on a route whose originals anyone may see: the whole file goes out, with its full size and its EXIF. Such an answer is not cached.

| | Without | With `.fallback_to_original()` |
|---|---|---|
| The month's free quota of Cloudflare Images is used up | 503 | the original |
| Cloudflare Images does not answer | 502 | the original |
| There is no such original, or the width is not declared | 404 | 404 |
| The browser takes none of the formats | 406 | 406 |
| The file is not an image, or is broken | 500 | 500 |
| The file is over 20 MB | 500 | 500 |

- **Cost.** Cloudflare counts each combination of an original and a width once in a calendar month, whatever the format and however often it is asked for. 5,000 a month are free, and over that the Images Paid plan is $0.50 for 1,000 ([pricing](https://developers.cloudflare.com/images/pricing/), read on 2027-01-01). 1,000 photos at three widths are 3,000. Without the Paid plan nothing is billed: an image that is not in the cache is the first line of the table until the next month.
- There is nothing to create at Cloudflare for the binding, and no setting of the zone is changed. It works on a `workers.dev` address, on a domain and under a [base path](#a-whole-site-under-a-path-base_path).
- A page generated at build time can show these images too. A render program in a package of its own needs `images = ["self"]` in its settings, for the page's CSP ([web app manifest and icons](#web-app-manifest-and-icons)).
- `hermet dev` does not resize: every width is the original, as it is.
- **Not supported**: cropping, a width taken from the request, and images for members only.

[`examples/images`](examples/images/README.md) has both kinds: photos that visitors send, and a picture of the site.

### Files at a fixed URL (`public/`)

Some URLs are decided outside the site: browsers ask for `/favicon.ico` without being told, crawlers read `/robots.txt`, an `og:image` needs an address that stays the same. Files placed under the site's `public/` directory are served under their own names.

```
public/
  favicon.ico                  → /favicon.ico
  icons/app-192.png            → /icons/app-192.png
  app.webmanifest              → /app.webmanifest
  robots.txt                   → /robots.txt
  .well-known/security.txt     → /.well-known/security.txt
```

- **Every file in `public/` is published**, named by the site or not, and without authentication: Static Assets answers them before the Gate runs.
- Allowed kinds: images (png, jpg, jpeg, webp, avif, gif, ico, svg), a web app manifest (`.webmanifest`), plain text (`.txt`) and XML (`.xml`), with a lowercase extension. HTML, JS, CSS, JSON and files without an extension fail the build, so a page, a Service Worker, `_headers` or `_redirects` cannot be placed from here. Fonts go in `assets/`.
- Names follow the rules of `assets/` (alphanumerics, `-`, `_`, `.`; no name starting with `.`), with one exception: the first folder may be `.well-known`. Nothing may be placed under `assets/`, `static/` or `__hermet/` (Hermet writes there), and no path may start with `_worker.js` (the upload of public files stops on it). Symbolic links are not allowed, including `public/` itself. At most 30 files.
- When to use which: a file referenced only from your own pages goes in `assets/` (the content-hashed name lets browsers keep it for a year). `public/` is for files whose URL someone else decides.
- The build copies each file to `.hermet/public/` under its own name. There is no long cache: the name does not change with the content, so the browser asks again each time and Static Assets answers 304 when nothing changed. Every file is served with `X-Content-Type-Options: nosniff`. A `.txt` is also served as `text/plain; charset=utf-8`: the build writes that type into the file's rule, because Static Assets otherwise answers `text/plain` without a charset, and plain text has no way to name its encoding inside the file. A `.txt` that is not UTF-8 stops the build, with its path.
- The CSP follows what the folder holds, with no declaration: `img-src 'self'` when it holds images, `manifest-src 'self'` when it holds a `.webmanifest`. The page template can include a `<link rel="icon">` or `<link rel="manifest">` to reference these files.
- SVGs get the same `/*.svg` rule as in `assets/`. XML gets a rule of the same kind, because XML opened directly is also a document that can run script (`<script xmlns="http://www.w3.org/1999/xhtml">`). Crawlers and feed readers do not apply a CSP, so a sitemap or a feed is read as before. The public-directory check verifies it for every XML file (`public.xml`), as it does for SVGs.
  ```
  /*.xml
    Content-Security-Policy: default-src 'none'; sandbox
    X-Content-Type-Options: nosniff
  ```
- A route written at the same URL as a file (`Page::at("/robots.txt", …)` beside `public/robots.txt`) stops the Worker when the manifest is built: the file would answer and the route would never be reached. A route with a `{param}` that also matches (`/{slug}`) is allowed; the file answers its own URL. A statically generated page at a file's URL stops static generation.
- Text that is built in code or read from D1 (a sitemap of the articles) is still `Api::get` at `bundled(…)` or `shared(…)` ([Forms, APIs, and cache purge](#forms-apis-and-cache-purge)). `public/` is for files that are the same until the next deploy.
- In a site whose pages are rendered natively by a package of its own, `public/` belongs to the site (beside `cloudflare.rs`), not to the render package. The render package cannot see it, so the pages it renders still declare `images = ["self"]` or `manifest = ["self"]` in its Cargo.toml ([Web app manifest and icons](#web-app-manifest-and-icons)).
- After creating or removing `public/` or `assets/` (or `static/`) itself, build with `hermet build`, `hermet dev` or `hermet deploy` (`hermet check --full` notices too): they tell the build which of the folders are there (`HERMET_PUBLIC_FOLDERS`), and cargo runs the site's build script again when that changes. Cargo is told to watch only the folders that are there (a missing one would recompile the site on every build), so a build started with cargo directly (`cargo build`, `cargo test`, `worker-build`) may pick up a new folder only at the next change to the sources, and each switch from one way of building to the other (the commands, then an editor's `cargo check` of the same target and profile, and back) runs the build script again. Changes inside a folder that is already there are seen either way. A file of `assets/` that nothing names is not watched, so changing it compiles nothing again. A render package of its own (`run_static`) always watches `public/` and `static/`, as it may have neither.
- The samples are `examples/min-form` (`public/favicon.svg`, `public/robots.txt`, `public/.well-known/security.txt`) and `examples/guide` (`public/favicon.svg`, `public/icons/`, `public/manifest.webmanifest`, on a site with static generation).

### Audio and video

The CSP is `default-src 'none'`, so by default neither `<audio>` nor `new Audio()` can play anything. A site that plays media declares the allowed sources in Cargo.toml, which adds `media-src` to the CSP.

```toml
[package.metadata.hermet]
media = ["self", "blob"]
```

- The only allowed values are `"self"` (URLs on the same site) and `"blob"` (`blob:` URLs created by page JS with `URL.createObjectURL()`). Other sites and `data:` are not allowed; any other value fails the build.
- `"blob"` is for playing audio received from a POST API as a `blob:` URL. Only the page's own JS can create a `blob:` URL, scripts are allowed by hash only, and Trusted Types is enforced, so injected code has no way to create one.
- Without the declaration, no `media-src` is added.
- Serve the audio files themselves with `Api::get(shared(…), …)` (the same audio for everyone, cached) or `Api::get(only_for(…), …)` (members-only audio). Both honor Range requests, so seeking works (see [Forms, APIs, and cache purge](#forms-apis-and-cache-purge)).

### Web app manifest and icons

A manifest or icons placed in `public/` need no declaration ([Files at a fixed URL](#files-at-a-fixed-url-public)). A page that loads a web app manifest (`<link rel="manifest">`) or icons that the site places at fixed URLs another way (during static generation, or from a render package) declares it in Cargo.toml. The declaration adds `manifest-src 'self'` and `img-src 'self'` to the CSP. "Manifest" here means the Web App Manifest that browsers read, not Hermet's manifest (`src/manifest.rs`).

```toml
[package.metadata.hermet]
manifest = ["self"]
images = ["self"]
```

- The only allowed value is `["self"]` (same site only). An empty array `[]` is the same as omitting the key. Any other value fails the build. Without the declarations, the build still adds `img-src 'self'` whenever the site names images of `assets/` or `public/` contains images, and `manifest-src 'self'` whenever `public/` contains a `.webmanifest`; otherwise neither directive is added.
- Both declarations apply to pages rendered by the Worker and to statically generated pages. (For other directives, a site using static generation can edit `_headers` itself.) When static generation renders natively, write the declarations in the render package's Cargo.toml (`examples/guide/render/Cargo.toml`).
- The site supplies the files and the corresponding `<link>` elements. Any site can place them in `public/`; a site that uses static generation can also place files at fixed URLs during generation.
- **When the manifest's URL needs a login to be fetched** (the site is behind Cloudflare Access, for one), write `crossorigin="use-credentials"` on the link, although the manifest is on the page's own origin:

  ```html
  <link rel="manifest" href="/manifest.webmanifest" crossorigin="use-credentials">
  ```

  A browser fetches a manifest without cookies, on the same origin too, unless the link says this. The request then arrives as one from a visitor who is not logged in, and the answer is the login page, or a redirect to it, in place of the manifest. The pages are shown as usual, but the browser has no manifest: it may not offer to install the site, and where the site can still be added to the home screen, the name, the icons and the other settings of the manifest are not used. That a logged-in page is shown says nothing about the manifest; look at the manifest's own request (DevTools: Network). A login page as its response says only that the request was not logged in, which an expired session gives too: look at the cookies the request carried. If the login's cookie is not among them, the link needs the attribute. A redirect to another host can also show in the console as a violation of `manifest-src 'self'`, which is the effect and not the cause. `examples/guide` writes the link this way (`render/src/main.rs`). Where the manifest needs no login, the attribute is not needed.
- A page that registers a Service Worker also needs `worker-src` and a Trusted Types policy. `Config::service_worker` declares the site's Service Worker, and Hermet writes it and both ([Offline pages](#offline-pages-a-service-worker)). `examples/guide`, written before the declaration, still places its own `/sw.js` and edits `_headers` during generation.

### Shared data

A page's Load reads data through `Shared`, from a D1 database declared in the manifest. A site normally has one database, with a table for each kind of data (`articles`, `posts`, `carts`), and declares it here: the Shared Renderer reads it, and forms, APIs, Server Islands and the scheduled job read and write the same database through `ctx.bindings()`.

```rust
App::new(hermet::generated!()).shared_d1("DB")   // the D1 database the Shared Renderer may read

pub async fn load(ctx: context::Page) -> Result<Option<ProductView>> {
    let id = ctx.params().require("id")?;
    let row: Option<Row> = ctx.shared().first("DB", "SELECT * FROM products WHERE id = ?", &[id.into()]).await?;
    …
}
```

- `Shared` is read-only. It accepts a single statement that starts with `SELECT`.
- Use `ctx.shared().first` for one row (`Option<Row>`) and `ctx.shared().all` for several (`Vec<Row>`; same arguments). `Row` is a `serde::Deserialize` type that you define.
- Server Islands, forms, APIs, and middleware do not receive `Env`. They get their connections from `ctx.bindings()` (an `Api::get` at `shared(…)` or `bundled(…)` has none; middleware receives the same `Bindings` as an argument; `d1`, `kv`, `secret`, `var`): any D1 or KV of the site, the declared one included, to read and to write. A form can write what every visitor sees and purge its pages in the same request:
  ```rust
  let db = ctx.bindings().d1("DB")?;
  db.batch(vec![/* INSERT INTO articles …, UPDATE posts SET status = 'published' … */]).await?;   // one transaction
  ctx.purge(&[Purge::Tag("articles".into())]).await?;
  ```
  `bindings()` refuses six things only: the session KV (use `ctx.sessions()`), Hermet's session signing keys (`HERMET_SESSION_KEY_*`), webhook signing secrets, the tokens of program APIs (`Callers::bearer`), the secret of a login flow (`EmailLogin::secret`), and Hermet's own Durable Object bindings of the WebSocket routes.
- **Access to shared data.** A page's Load has no access to the visitor's session and can only run `SELECT` queries. The queries determine which data appears in the shared HTML. For example, a shop can read product descriptions from a database that also holds customers' orders.

A Load can also read a KV namespace declared with `App::shared_kv`. `Shared` only reads it:

```rust
App::new(hermet::generated!()).shared_kv("NOTICES")   // a KV namespace for shared data

pub async fn load(ctx: context::Page) -> Result<Option<NoticeView>> {
    let text: Option<String> = ctx.shared().kv_text("NOTICES", "banner").await?;
    let notice: Option<Notice> = ctx.shared().kv_json("NOTICES", "maintenance").await?;   // Notice: serde::Deserialize
    …
}
```

- The four readers are `kv_text` (`Option<String>`), `kv_json::<T>` (`Option<T>`), `kv_bytes` (`Option<Vec<u8>>`), and `kv_html` (`Option<TrustedHtml>`: already-converted HTML, checked against the allowlist as `first_html` does for D1).
- A key that is not there is `Ok(None)`: a normal case that the page handles. A KV that was not declared with `App::shared_kv`, JSON that does not fit `T`, and HTML that fails the check are `Err`: the page becomes a 500 and is not stored.
- `Shared` has no way to write and does not hand out the `KvStore`. Forms, APIs (except an `Api::get` at `shared(…)` or `bundled(…)`), Server Islands, webhooks and the scheduled job read and write the same KV through `bindings().kv(…)`.
- The session KV (`App::sessions`) cannot be declared as shared data: the manifest stops at startup, whichever of the two is written first. Two binding names for one namespace ID are stopped by the build check.
- **D1 or KV**: in production, Cloudflare KV is eventually consistent. A purge removes the Shared Renderer's cached pages, but a page rendered right after a write may still read the old value from KV and cache it again. Keep data that must change at once (stock, status) in D1, and data that may lag a little (notices, settings, guidance text) in KV.

### Rendering and serving HTML

Guidelines for where HTML is rendered, where it is served from, and when it is checked.

- **Render at build time (static generation)**: pages are turned into finished HTML at build time, written outside the Wasm (to `.hermet/public`), and served by Static Assets. Even pages that read data have identical content in every location. A program of the site's renders them natively on the build machine (`hermet::write_prerendered`); `cloudflare.rs` chooses static generation for the mode and Cargo.toml names the program's package. **Static generation needs neither Node.js nor Wrangler.**

  ```rust
  // A path without a {param} is one page: written at that path (/about becomes about.html)
  .page(Page::at("/about", pages::about::load).prerender())

  // A page of fixed text needs no load: the HTML file is the page (hermet::html!, see Pages)
  .page(Page::at("/terms", hermet::html!("pages/terms.html")).prerender())

  // A path with a {param} is many pages: the list says which exist
  .page(Page::at("/guide/{part}/{page}", pages::guide::page()).prerender_each(pages::guide::paths))  // paths: fn() -> Vec<String>

  pub fn paths() -> Vec<String> { vec!["/guide/part3-handlers/3-6-connect-tcp/".into()] }
  ```

  - `.prerender()` writes the page at the path given to `Page::at`. On a path with a `{param}` the manifest stops at startup and names `.prerender_each(paths)`.
  - `.prerender_each(paths)` writes one page for each URL of the list; each URL must match the page's path. A URL that ends with `/` is written as a folder (`/guide/a/` as `guide/a/index.html`), any other as a file (`/guide/a` as `guide/a.html`). A path without a `{param}` can use it too: it is the way to serve that page as a folder (`Page::at("/about", …).prerender_each(|| vec!["/about/".into()])`), since a path given to `Page::at` cannot end with `/`.
  - Until 0.8.0 the method with the list was named `.prerender(paths)`. A site written for it does not compile (`.prerender` takes no argument now): write `.prerender_each(paths)` in its place, which generates the same files. Where the list holds only the path given to `Page::at`, `.prerender()` does the same, and the function that returned the list can be deleted.

  ```rust
  // cloudflare.rs: static generation for the mode (`hermet build` and `hermet deploy` run it)
  Config::new().build(Build::prerender()).worker(Worker::new("my-site").compatibility_date("2026-11-13"))
  ```

  - `.prerender()` and `.prerender_each(…)` replace `.cache(…)` and `.until_deploy()`; you do not choose a cache duration.
  - The Worker does not carry a generated page. It never renders one (Static Assets answers with the finished HTML, and the Gate answers 404 for a URL that was not generated), so when the Worker is built, `.prerender()` and `.prerender_each(…)` keep neither the page's `load` function nor the function that lists the URLs: they, and the templates only they use, are compiled into the render program alone. This holds for a `load` function given to `Page::at` (a page given as `hermet::html!(…)` is one), and for the layout's function given to `.layout(f)` after it (`Page::at(pattern, load).layout(layout).prerender()`): a layout that a page rendered on request also uses stays in the Worker, for that page. A `PageBody` is kept, because it holds its `load` behind a pointer from the moment it is made: the page is generated the same, the Worker is larger, and the render program prints a warning that names the page and the form to write (`warning: page /about is generated at build time, and its load and templates are in the Worker's Wasm too …`). For this, `Page::at(pattern, load)` returns a `PageAt` with a third type parameter that is not the default one (0.2.0). The usual chain, `Page::at(…).cache(…)` or `.prerender()`, is written as before; a function of your own that names the type is not: `fn f<V: DocumentTemplate>(page: PageAt<Bundled, V>) -> Page` no longer takes what `Page::at(pattern, load)` returns, and becomes `page: PageAt<Bundled, V, impl hermet::PageContents>`. Measured on the Hermet website with its 17-chapter guide (2026-11-30): the Wasm is 830,596 bytes, where it was 1,042,622 while the Worker kept the pages.
  - A generated URL that ends with `/` is written to `<path>/index.html` (served at `/<path>/`; `/<path>` is redirected there with a 307). Otherwise it is written to `<path>.html` (served at `/<path>`).
  - This is Static Assets' default `html_handling` (`auto-trailing-slash`), and static generation needs it: a page's header rules (its Content-Security-Policy), canonical URL and `sitemap.xml` entry are written with the generated URL, and under another `html_handling` the page is served at another address, without those headers. A site with static generation that sets `Assets::html_handling` to another value is stopped before the build. Both forms are there with the default: generate `/a/` or `/a`.
  - Static generation (in `hermet build` and `hermet deploy`) runs worker-build (which writes the static files, the Client Island JS and their `_headers` rules) and the render program (`cargo run --locked -p <native> -- <temporary directory>`), which writes the pages and their `_headers` rules (the headers the Gate adds to pages, except `Cache-Control`: see below). No Worker is started to render.
    - **The two are compiled at the same time** where the machine allows it, with the same files as the result. On GitHub's Linux runners (4 cores, 2027-01-01), the first build of hermet.build (746 pages) took about 77 seconds instead of 85, and a build after a change in one template 12.1 instead of 16.5. Together they run as many jobs as one Cargo would: `CARGO_BUILD_JOBS`, or `build.jobs` in Cargo's configuration, or the number of CPUs.
    - They are compiled one after the other, which needs less memory, when that number is 1, when less than 2 GB of memory is available (on Linux, what is left under the limit of the container or cgroup counts too, and cached files do not count as used; macOS is not checked), and when a `make` or a Cargo that shares its jobs started `hermet`. The 2 GB is provisional and is no guarantee: a large site can still run out of memory above it. If that happens, set `CARGO_BUILD_JOBS=1`.
    - A site that names its own build command (`build`, below) has its pages rendered after that command, as it can write what the render program reads.
  - A generated page is served with `Cache-Control: public, max-age=0, must-revalidate`, not with the `private, no-store` of a page the Gate answers: its HTML is the same for everyone and changes only at a deploy. A browser may keep the page, and asks whether it has changed before it uses its copy for a new visit (Static Assets answers 304 when it has not), so a deploy is seen at the next visit. Back and Forward can restore a saved copy without a request, so they may show an earlier version after a deploy, until the next visit or a reload ([how this was checked](docs/verification.md#cache-control-of-a-generated-page)).
  - When the mode declares the site's public origin (`Config::public_origin`), every generated page names its canonical URL, and `sitemap.xml` is written with the generated pages ([canonical URLs and `sitemap.xml`](#canonical-urls-and-sitemapxml)).
  - A mode with static generation always serves `.hermet/public` (Hermet adds it to the configuration).
  - Generated URLs may contain only alphanumerics, `-._~`, and `/`. `hermet::write_prerendered` rejects a URL whose file was already written in the run, and URLs under paths Hermet reserves (such as `/assets/`). With the render program in the site's own package, the URLs come from the manifest itself (`.prerender()`, `.prerender_each(paths)`), so the generated files and the pages the Gate answers 404 for cannot differ.
  - For site-specific post-processing of the finished files, set `[package.metadata.hermet.prerender] assemble = ["<command>", "<arg>", …]` in Cargo.toml. (When rendering natively, you can do this inside the render program instead, as `examples/guide` does for its `<head>`. Body content converted at build time needs no post-processing: see `hermet::built_html` below.) The rendered pages and `_headers` are in a temporary directory (the `HERMET_PRERENDER_OUT` environment variable), and the post-processing step edits them there. The build command can be changed with `build` (default `["worker-build", "--release"]`).
  - After post-processing, the finished HTML that will actually be served is checked. If any check fails (including a rendering failure), generation fails.
    - The `_headers` rule for the URL includes `content-security-policy`.
    - Every `<script>` and `<style>` in the page is allowed by a hash in the CSP.
    - Same-site files referenced by `<script src>`, `<link href>`, `<img src>`, and `<source src>` exist (references are resolved against the page URL; `../` works).
    - `_headers` stays within its limits (2,000 characters per line, 100 rules).
    - Nothing is placed at a path that hermet-build already wrote.
    - **A link to an `id` the linked page does not have is a warning** (`public.fragment`), and does not stop the build: `warning [public.fragment] .hermet/public/guide/a/index.html: the link "/guide/setup/#instal" names an id that /guide/setup/ does not have. It opens the page and does not scroll`. The links of templates and of converted content are both looked at, on the finished pages. The same link on several pages is one warning, which names up to 11 of them.
      - Only links from a generated page to a generated page (itself included) are looked at. A page rendered on request, another site, a file that is not HTML, and an address in `_redirects` are not. A page with a `<base href>` is left out, and if `_redirects` has a pattern (`*`, `:name`), only links inside the page are checked.
      - The page a path names is found as `hermet::rewrite_content_anchors` finds it (below). The path is percent-decoded first, and a relative link is resolved against the page's URL. The fragment is compared as a browser compares it: as it is in the URL (percent-encoded where it is not ASCII), then percent-decoded. An empty fragment, `#top` and a text fragment (`#:~:text=…`) need no element.
      - An element that a Client Island adds after the page loads is not in the finished HTML, so a link to its `id` gets the warning too. The contents of a `<template>` are not in the document either: an `id` in it does not count, and its links are not looked at. In a declarative shadow root (`<template shadowrootmode>`) the links are looked at, and its `id`s do not count, because a fragment does not reach into a shadow root.
      - A named character reference other than `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;` and `&nbsp;` is not decoded. A link that has one is left out, and so are the links to a page that has one in an `id`.
    - If your post-processing adds rules to `_headers`, do not remove the CSP (`! Content-Security-Policy`) in a rule that matches a page. Generation stops even if another rule adds it back, because Cloudflare does not necessarily apply rules in the order they are written.
  - **If generation or a check fails, the new output is not applied and the deploy is aborted. `.hermet/public` (including the HTML and `_headers` from the previous static generation) is restored to its state before the run.**
    - The Worker build output (the folder of `main`, `build/`) is not restored. If the build succeeds and a later step (rendering, post-processing, checks) fails, the Worker is the new build and `.hermet/public` is the previous one.
    - Static generation and regular Worker builds share a lock on the same site. A second build waits for the first to finish (up to 30 minutes).
    - `previous`, `rebuild-stamp`, `public-contents`, `prerender.lock`, and `prerender-manifest` under `.hermet/` are Hermet's working files for this. Do not touch them.
  - Cloudflare limits `_headers` to [100 rules on both Workers Free and Workers Paid](https://developers.cloudflare.com/workers/platform/limits/#static-assets). One rule can cover many pages. Hermet initially writes one rule per generated page. If the total, including existing rules, is 100 or fewer, Hermet leaves the rules as they are. Above 100, Hermet first tries to combine rules for pages in the same folder with identical headers into one `/parent-folder/:p/` rule.
    - If more than 100 rules remain, Hermet tries sibling folders. For example, `/docs/v1/setup/start/` and `/docs/v1/tools/install/` can share `/docs/v1/:folder/:page/`. Only the last two segments vary. A broad `/docs/v1/*` would also match redirects and other files. If one page needs a different policy, Hermet keeps the earlier rules for that group. Other groups can still share a rule.
    - Only rules for pages whose URL ends with `/`, carrying just the four headers Hermet adds to pages (and the version header of the site's [Service Worker](#offline-pages-a-service-worker), when it has one), are collapsed. Pages that overlap with rules you added to `_headers` or `_redirects` are not.
    - **With a Service Worker**, each stored page's rule carries that page's own `hermet-sw-version`, so no two of those rules are identical and they are not collapsed as they are. Only if both passes together still leave too many rules does Hermet give the stored pages one version and repeat the two passes as needed. The build says so (`Service Worker: _headers has more rules than it may, so the … stored pages carry one version …`). Pages with different headers (another policy, say) are still kept apart, and a site that has more than 100 rules after that stops as before. What one version changes for a visitor is in [Offline pages](#offline-pages-a-service-worker), Versions.
    - **Collapsing changes exactly one thing**: the 307 redirect from a differently percent-encoded URL for a page (`/x/%61/`) to the canonical URL (`/x/a/`) also carries the four page headers.
    - If the total still exceeds 100, generation stops and reports the rule count and the limit (nothing is applied), and then, for each folder whose page rules were left as they were, what stood in the way: the pages that differ from the others and the header they differ in (`/search/ differs from the other pages in content-security-policy`), a page with a header Hermet does not add or with no rule, the rule of yours that also matches a page, or the source in `_redirects`. When nothing was collapsed because of `assets.not_found_handling` (see below) it says that instead, and a page whose header lines are in another order than the others is named with that. The folder with the most page rules comes first; up to three pages are named for a reason and the rest are counted. For a rule spanning two segments, moving the page to a sibling folder under the same prefix still leaves it in the group. Keep different policies under separate prefixes.
  - The exact rules of the checks, how restore works, the details of collapsing, and the production verification records are in [docs/verification.md](docs/verification.md).
  - The same checks can be run on the whole folder before serving: `hermet-check-public [folder]` (default `.hermet/public`; install with `cargo install --path crates/hermet-build --bin hermet-check-public`). Use it when your own build places finished HTML without going through static generation, or as a last check before deploying. It exits with 0 if there are no problems and 1 otherwise; the warnings about links (`public.fragment`) are printed and do not change that. From Rust, `hermet_build::prerender::diagnose_public(folder)` returns the list of diagnostics, and `diagnose_fragments(folder)` the warnings about links.
  - The whole flow from generation to applying the output is callable from Rust: `hermet_build::prerender::generate_resolved(site_dir, &Options { progress }, None, &resolved)`, with the resolved configuration of the mode (`hermet build` and `hermet deploy` call it, or `generate_sharing_jobs`, which compiles the Worker and the render program at the same time under a limit you give). Static generation needs neither Node.js nor Wrangler. On failure it returns the step that failed (`Step`: configuration, build, render, post-processing, check, apply, and so on), the page URL when known, and a list of reasons. Progress lines are passed to `progress`, so the caller decides whether to print them.
  - Only what static generation applied last time is removed (recorded in `.hermet/prerender-manifest`). Files written by hermet-build, such as the files of `assets/` and their rules, are left alone. This cleanup also runs when you switch to a mode that builds the Worker without static generation. If static generation was interrupted, Hermet first restores the previous output and requests a rebuild of the public files.
  - In production, Static Assets serves the finished HTML. If a request matching the page's path pattern reaches the Gate (for example, a URL that was not generated), the Gate returns 404 without calling Load. There is no fallback to dynamic rendering. The endpoint that lists URLs to generate also returns 404 in production.
  - Pages with a Server Island, `only_for`, `cloudflare_access`, or `redirect_with` cannot be prerendered (neither the Gate nor the Shared Renderer entrypoint runs for them in production). Passing one to the manifest stops the Worker at startup.
  - Child processes started by static generation (the build, the render program, post-processing) do not receive environment variables starting with `CLOUDFLARE_`, nor `CF_API_TOKEN`, `CF_ACCOUNT_ID`, `CF_API_KEY`, or `CF_EMAIL`. Site commands (including `build.rs`) do not inherit those variables. Rendering does not need them.
  - A site that chooses static generation in `cloudflare.rs` and names no render package stops in `hermet check` and `hermet build` with `site.prerender_native_missing`, which says what to write where.
- **The render program in the site's own package** (`examples/prerender-worker`, `examples/status`): the manifest says which pages are generated, and it is the only place that does. The render program is one line, after the lines that bring the site in: it walks the manifest and, for each URL of each page declared with `.prerender()` or `.prerender_each(paths)`, calls that page's own `load` and writes the result. The site's code is compiled twice, as the Worker's library (wasm32) and natively as part of the program. The manifest is the same for both, and a page's `load` is normally written once; a `load` that calls something only the native build has (`hermet::built_html`) is written once too, with `#[hermet::build_time]`, as shown below. A one-screen tool that needs no login and no storage on the server (a task list kept in the browser, a calculator, a converter) can be built this way: generate the page at build time, and put everything that happens after it in a Client Island.

  ```rust
  // my-site/src/manifest.rs
  pub fn app() -> App {
      App::new(hermet::generated!())
          .page(Page::at("/notes/{slug}", pages::note::load).prerender_each(pages::note::paths))
  }

  // my-site/src/pages/note.rs
  pub fn paths() -> Vec<String> {
      vec!["/notes/hello/".into(), "/notes/second/".into()]
  }
  pub async fn load(ctx: context::BundledPage) -> Result<Option<Note>> {   // called at build time, once per URL of paths()
      Ok(find(ctx.params().require("slug")?))
  }

  // my-site/src/bin/render.rs: the whole file
  // The site, read from src/lib.rs as a module (the library is a cdylib alone: see Cargo.toml)
  #[cfg(not(target_arch = "wasm32"))]
  #[path = "../lib.rs"]
  mod site;
  // The site's modules at the root of this program too, so that `crate::pages` and `crate::components` in the
  // site's files mean the same here as in the Worker
  #[cfg(not(target_arch = "wasm32"))]
  use site::*;

  hermet::render_main!(manifest::app);
  ```

  ```toml
  # my-site/Cargo.toml
  [lib]
  crate-type = ["cdylib"]            # no rlib: with one, the Worker is built without LTO

  [[bin]]
  name = "render"
  path = "src/bin/render.rs"
  test = false                       # the site's tests run once, in the library

  [package.metadata.hermet.prerender]
  native = "my-site"                 # the site's own package name
  ```

  - **Why the program reads `src/lib.rs`, and the library is a `cdylib` alone.** With `rlib` beside `cdylib`, Cargo does not apply `lto = true` to the crate, and the Worker's Wasm can be larger. On 2026-12-29, adding `rlib` increased the size by about 10% for both the site `hermet new` makes (828,056 to 914,896 bytes) and this repository's website (866,220 to 951,633 bytes). Both comparisons used Hermet 0.14.4, Rust 1.101.0 on Linux and the `worker-build --release` step of `hermet build`. So the render program does not use the site as a library. It reads `src/lib.rs` as a module of its own (`#[path = "../lib.rs"] mod site;`), natively only, and `use site::*;` puts the site's modules at the root of the program, where the site's files look for them (`crate::pages`, `crate::components`).
    - A module declared in `src/lib.rs` that another file names with `crate::…` is `pub mod` (or `pub(crate) mod`): `use site::*;` brings in nothing private, and the program stops compiling with `unresolved import`.
    - `test = false` on the `[[bin]]`: the program holds the site's code, so without it `cargo test` runs the site's unit tests twice, once in the library and once in the program.
    - In the program the site's items are not a library's: a `pub` item that nothing calls is reported as never used there. Remove it, or mark it `#[allow(dead_code)]` if a test is what uses it.
    - A site that is used as a library keeps `rlib`: an integration test in `tests/` or another crate that writes `use my_site::…`. It is then built without LTO. To have both, move what the other crate uses into a package of its own.
    - **A site made before this** (with `crate-type = ["cdylib", "rlib"]` and `hermet::render_main!(my_site::manifest::app);`) changes two files: `Cargo.toml` and `src/bin/render.rs`, to the forms above. `hermet update` does not change them. Then run `hermet check --full` and `hermet build`: both must end without a new warning.
  - Only a page whose `load` cannot read `Shared` (`context::BundledPage`, or `load()` without arguments) can be declared with `.prerender()` or `.prerender_each(…)` (as for `.until_deploy()`; anything else does not compile). The program runs on the build machine, where there is no D1 or KV: the page uses what is deployed with the code (constants, `include_str!`, functions of the site). For pages from a folder of Markdown, declare the folder with `App::markdown` (below). To generate pages from other sources, such as Markdown converted by a tool of your choice, use a render package of its own (below). The rule is the same there: a manifest entry with `.prerender()` or `.prerender_each(…)` is optional in that form and its `load` is never called, and it still may not be one that can read `Shared`.
  - A `load` called at build time cannot use the Worker runtime either: the time (`worker::Date::now()`), random numbers, `fetch`. There is no Worker there, and such a call stops the generation.
  - The generation stops, with the URL and the page's path in the reason (exit code 1), when:
    - a URL of `paths()` does not match the page's path (`/note/a` for `Page::at("/notes/{slug}", …)`);
    - another route answers that URL in the Worker: with `/notes/{slug}` generated and a page at `/notes/search`, listing `/notes/search` would put a generated note where the search page is, since Static Assets answers before the Gate. The same for a GET API at that URL;
    - `load` returns `None` or an error for a URL its own list names;
    - `load` waits for something, or panics;
    - the manifest itself stops (the checks that stop a Worker at startup: a generated page with a Server Island or `only_for`, `.prerender()` on a path with a `{param}`, a path that does not parse).
  - A URL of `paths()` may end with `/`: it is the same route, written as `<path>/index.html`.
  - The manifest, the pages' `load` functions and the entry points (`#[event(fetch)]`) are written once, without `#[cfg(target_arch = "wasm32")]`: `hermet` and `worker` build natively too, so `worker` is an ordinary dependency. Code that calls a Worker API runs only in the Worker; at build time only the `load` of the generated pages is called.
  - A `load` that calls something that exists only natively, such as `hermet::built_html` (below), which the Worker's Wasm does not have, is written once too, with `#[hermet::build_time]`. The manifest is the same for both builds, so the Worker's build compiles every `load` it names, also the `load` of a generated page, which the Worker never calls. The attribute compiles the body natively only and leaves the Worker's build a function of the same name and type:

    ```rust
    #[hermet::build_time]
    pub async fn load(ctx: context::BundledPage) -> Result<Option<Note>> {
        let body = hermet::built_html(convert(ctx.params().require("slug")?)).map_err(worker::Error::RustError)?;
        Ok(Some(Note { body }))
    }
    ```

    - The attribute says how the `load` is built, not that the page is generated: the manifest still declares that, with `.prerender()` or `.prerender_each(paths)`.
    - A page rendered on request (`.cache(…)`, `.until_deploy()`) cannot have such a `load`. The manifest stops at startup, before any request is answered, and the message names the page and what to write; `Page::at(…).layout(f)` keeps the mark, so the page is refused there too. A `PageBody` does not take such a `load` (it does not compile).
    - If the function were called in the Worker all the same, it would return an error that says it is marked `#[hermet::build_time]` and has no body there.
    - Inside the body, name what exists only natively by its path (`hermet::built_html(…)`). A `use hermet::built_html;` at the top of the file does not compile for the Worker; a `use` or a helper function that only the body needs is unused in the Worker's build, which warns, unless it is written inside the body or has `#[cfg(not(target_arch = "wasm32"))]`.
    - It goes on an `async fn` without type parameters that says what it returns.
    - `examples/prerender-worker` has one (`src/pages/built.rs`): CI builds it for the Worker and natively, and `tests/prerender.mjs` checks that the page rendered on request of `examples/prerender-refusals` is refused.
  - `hermet::render_main!` writes both forms of `main`: natively, the folder to write to is the first argument (`hermet build` passes a temporary one) and the exit code is 0, 1 with the reason, or 2 without the argument; in the Worker build the binary is compiled too and `main` is empty. To do more around it, call `my_site::manifest::app().write_prerendered(out)` from your own `main`.
  - Until 2026-11-30 the render program repeated the list by hand and rendered a view of its own (`paths()` and `view()` beside `load()`), and nothing checked that it agreed with the manifest.
  - Client Islands work as on any page: the Worker build writes their JS to `.hermet/public`, and the page loads it with the hash the page's CSP allows.
  - The sample's `node tests/prerender.mjs` generates the page with `hermet build`, then serves it with `hermet dev --no-build` and checks the page, its Client Island's JS, the 404 for URLs that were not generated, and the rejection of pages that cannot be prerendered. It also runs in CI.
- **Pages from a folder of Markdown** (`App::markdown`, `examples/markdown`): a documentation site or a blog writes its pages as Markdown files in a folder of its package. The manifest names the folder and the function that puts a page in a template: Hermet's standard page (`hermet::markdown::page`), or a function of the site's own. The render program of the site's own package (above, one line) reads the folder, converts each file, checks it, and writes its page. The site writes no code that reads the files, converts them, rewrites their ids or checks their links.

  A site starts from Markdown alone, and adds one thing at each step:

  | To change | The site adds | It writes |
  |---|---|---|
  | Nothing: start | `.md` files | Markdown |
  | How the pages look | `style.css` in the folder | CSS |
  | The HTML around the content | `layout.html` in the folder | HTML |
  | What the pages do in the browser | a `<script>` in that `layout.html` | JavaScript |
  | What a page is made of | a page function of its own | Rust |

  ```rust
  // my-site/src/manifest.rs
  pub fn app() -> App {
      App::new(hermet::generated!())
          // content/index.md is /docs/, content/setup.md is /docs/setup/, content/guide/links.md is /docs/guide/links/
          .markdown(hermet::markdown!("content").at("/docs/"), hermet::markdown::page)
  }
  ```

  ```
  content/
  ├── layout.html   optional
  ├── style.css     optional
  ├── index.md
  └── guide/
      ├── index.md
      └── links.md
  ```

  Enable `features = ["markdown"]` on the `hermet` dependency in the site's Cargo.toml. Without the feature, `hermet::markdown!` does not compile, and the message names the feature to add. In a mode whose `cloudflare.rs` has no `Build::prerender()` it does not compile either: the folder would have no pages. The rest of the setup is that of the render program in the site's own package: `Build::prerender()` in `cloudflare.rs`, the `[[bin]]` with `hermet::render_main!`, and `native = "<the site's package>"` in Cargo.toml. A site made by `hermet new` has that rest already, and `hermet new my-docs --template docs` makes a site with all of it, the feature and a folder of two pages ([The `docs` template](#the-docs-template-a-site-of-markdown-pages)).

  - **The standard page** (`hermet::markdown::page`): the site writes no Rust and no template for its pages. Each page is put in the standard layout, a whole document with the title and the description in `<head>`, a skip link (`<a class="md-skip-link" href="#md-content" lang="en">Skip to main content</a>`, shown on keyboard focus), a navigation of the folder's pages (`{nav}`, below), the content in `<main id="md-content" class="md-content" tabindex="-1">`, and links to the pages before and after (`{pagination}`). With no file but `.md` files in the folder, the pages are complete.
    - **The standard CSS** comes with the standard layout: a readable text size and line height, a maximum width, the navigation beside the content on a wide screen and above it on a narrow one, light and dark by the browser's setting, code blocks and tables that scroll, footnotes and quotes. No JavaScript. Its selectors have no specificity (each is inside `:where()`), and it is in the first layer of the page (below).
    - **The language.** On a site without languages, the standard layout says `<html lang="en">`; a site in another language sets `lang` in a `layout.html`. On a site with languages, it says the language of each page ([A folder of Markdown](#serving-a-site-in-its-languages)). By default, the words Hermet writes in `{nav}` and `{pagination}` (`Pages`, `Previous and next`, `Previous`, `Next`) are English; on a non-English page Hermet tags them with `lang="en"` and restores the page's language on the links (below). To write them in the folder's language, pass `.labels(hermet::markdown::Labels::new().nav("…").pagination("…").previous("…").next("…"))` on a site without languages, or `.labels(|lang| …)` on a site with languages. `Labels` uses setter methods so labels added in future releases keep their defaults without breaking existing code. On a folder with a page function of the site's own (instead of `hermet::markdown::page`), `.labels(…)` is not used and the build writes a warning. The standard skip link (`Skip to main content`) and footnote labels (`Footnotes` and `Back to reference N`) are marked as English. The notes inherit the document language.
  - **`style.css`** at the folder's root is the CSS of the folder's pages, and of no other page of the site: two folders can look different (`content/blog/style.css`, `content/docs/style.css`). It works alone, with the standard layout, and it also applies to the pages of a page function of the site's own. Its class names keep their names, as those of `src/global.css` do.
    - It cannot have `url(…)`, `@import`, `@charset` or `@namespace`: each stops the build, with the file and the line. A font or an image is named in `src/global.css`, which reads it from `assets/`. What a comment or a string holds is not read.
    - **A `@keyframes` of `style.css` cannot have the name of one in another file on the same pages.** A `@keyframes` of `style.css` with the name of one in `src/global.css`, in a template of the site, or in the folder's own `layout.html` stops the build: the names are not renamed, and the second would take the place of the first on the folder's pages. The name is compared as the browser reads it: `appear`, `"appear"` and the one after `@KEYFRAMES` are one name, and `APPEAR` is another. Another folder of Markdown can have the same name: its CSS is on other pages. The check is between files: a second `@keyframes` of a name in `style.css` itself takes the place of the first, as CSS has it. A class is another matter: a class of `global.css` written in `style.css` changes that class on the folder's pages, which is what the file is for.
    - **The layers.** The CSS of a page is in layers, in this order, and a later one wins:

      ```css
      @layer markdown-default, global, layout, components, pages, markdown;
      ```

      | Layer | What is in it |
      |---|---|
      | `markdown-default` | Hermet's standard CSS |
      | `global` | `src/global.css` |
      | `layout`, `components`, `pages` | the `<style>` of the site's templates; the `<style>` of the folder's `layout.html` is in `layout` |
      | `markdown` | the folder's `style.css` |

      So a rule of `src/global.css` wins over the standard CSS, and a rule of the folder's `style.css` wins over both and over the `<style>` of the folder's `layout.html`, whatever the selectors. This holds for normal declarations: with `!important`, the order of layers is the other way round, as CSS has it.
    - **How the CSS reaches a page** follows the site's own choice for its CSS (`css` in `[package.metadata.hermet]`):

      | The site | The CSS of a folder |
      |---|---|
      | the default (`css = "inline"`) | a `<style>` in the pages of the folder, with its hash added to the policy of those pages |
      | `css = "external"`, on a site with CSS of its own (`style-src` has `'self'`) | a file, `/assets/markdown.<hash>.css`, linked with its `integrity` |
      | `css = "external"`, on a site without CSS of its own (`style-src` has no `'self'`) | as the default: a `<style>` and its hash |

      The pages of a folder have their own `<head>` and their own policy, and every other page keeps the site's: the policy of a page outside the folder does not change, and neither does the policy of a page the Worker renders. `style-src` gains no `'self'` through a folder. On a site with a Service Worker, the CSS is stored with the pages: a `<style>` is part of the stored page, and a CSS file is one of the files the page names.
  - **`layout.html`** at the folder's root takes the place of the standard layout: the HTML around the content. It is a whole document (`<head>…</head>` and then `<body>`) with these values:

    | Value | What it is |
    |---|---|
    | `{title}` | the page's title |
    | `{description}` | the page's description (empty for a page without one) |
    | `{body}` | the converted content |
    | `{nav}` | the folder's pages, with the page being read marked |
    | `{pagination}` | links to the pages before and after |
    | `{hermet:head}` | as in every template of a site |

    ```html
    <!-- my-site/content/layout.html -->
    <!doctype html>
    <html lang="en">
    <head>
    <meta charset="utf-8">
    <meta name="viewport" content="width=device-width,initial-scale=1">
    <title>{title} | My site</title>
    <meta name="description" content="{description}">
    {hermet:head}
    </head>
    <body>
    <a class="skip" href="#main-content">Skip to main content</a>
    <header class="top"><x-menu><button type="button">Pages</button>{nav}</x-menu></header>
    <main id="main-content" class="article" tabindex="-1">{body}</main>
    {pagination}
    </body>
    </html>

    <style>
      .skip { position: absolute; inset-inline-start: -9999px; }
      .skip:focus { position: static; }
      .top { border-bottom: 1px solid; }
      .article h1 { font-size: 2.25rem; }
    </style>
    ```

    - `{body}` and `{hermet:head}` are required, once each. The others are optional. A value the list does not have stops the build. There are no loops and no conditions.
    - The render program reads the file with the parser of the site's templates, so the rules are the same: `{title}` and `{description}` are escaped where they stand (text, or a quoted attribute value); `{body}`, `{nav}` and `{pagination}` are HTML, and stand in the content of an element, not in an attribute and not in `<title>`; no value is the URL of an attribute (`href="{title}"`).
    - **A value stands before `</body>`.** A page ends at its last `</body>`, so a value after it would be in no page: the build stops, with the line. `{body}`, `{nav}` and `{pagination}` stand between `<body>` and `</body>`.
    - **A `<style>` is the layout's own CSS**, read as the `<style>` of a template of the site is ([Styles (CSS)](#styles-css)): a class it names is the file's own, renamed in the CSS and in the file's `class` attributes, so the layouts of two folders can each have a `.top`. It goes in the layer `layout`, on the pages of the folder alone, with the folder's `style.css`.
      - A class of the `<style>` must be in a `class` attribute of the file. The classes Hermet writes are not of the file (`md-nav`, `md-pagination`, `md-table`, `footnotes`, `align-right`): a rule for one of them stops the build, and goes in `style.css`. From the layout, reach the content through an element of the layout: `.article h1 { … }`.
      - Like `style.css`, it has no `url(…)`, `@import`, `@charset` or `@namespace`. A `<style>` inside a declarative Shadow DOM (`<template shadowrootmode>`) stops the build.
      - Its names are checked against the site's CSS, with the check the site's templates have: a class with the name of a class of `src/global.css` stops the build, and so does a `@keyframes` name that `global.css` or a template of the site has (the pages of the folder have the site's CSS too, and a second `@keyframes` of a name would change the site's animation on them).
    - **A `<script>` is the JavaScript of the folder's pages.** It is written as the `<script>` of a file under `src/components/` is, and it follows the same rules ([Client Islands](#client-islands)): one `<script>` in the file, at its top level; elements built without HTML from strings; `for` and `load` with the meanings they have there; `await import("name")` for a module of the site ([`src/modules/`](#libraries-and-shared-code-srcmodules)), and no static `import` on a site that has modules. No Rust is written for it.

      ```html
      <!-- my-site/content/layout.html, after </html>. The layout holds the element: <x-reading-time></x-reading-time> -->
      <script for="x-reading-time">
      customElements.define("x-reading-time", class extends HTMLElement {
        connectedCallback() {
          const words = (this.closest("main").textContent.match(/\S+/g) || []).length;
          this.textContent = `${words} words`;
        }
      });
      </script>
      ```

      - **How it reaches the browser.** The `<script>` is not in the pages as it is written. Its JS is a file, `/assets/hermet/markdown.<hash>.js`, named by its contents and served like a Client Island's JS (a year's cache, `nosniff`). The pages of the folder load it, and their policy allows it by its hash.
      - **The other pages do not change.** The pages of the other folders, the other generated pages and the pages the Worker renders do not load the file, and their policy is the one they had: `script-src` gains hashes alone, and on the pages of this folder alone. Nothing of it is in the Worker.
      - `/assets/hermet/` holds the files Hermet names itself. A Client Island or a module of the site can still be named `markdown` (`/assets/markdown.<hash>.js`). Two folders with the same JavaScript share one file, and `for` and `load` stay each folder's own: one folder can load the file for an element while the other loads it on every page.
      - **When it is loaded.** Without `for` and `load`: with every page of the folder. With `for="x-…"`: with the pages of the folder that have the element. With `load="hover"`, `load="visible"` or `load="media …"`: later, as for a Client Island. The file's integrity then joins the import map of the folder's pages, which is the site's import map with one more entry (a page has one import map), and a loader with this file alone stands beside the site's own loader, if the site has one. Each loader loads its own files and waits for its own elements.
      - **An element name is on one `<script>` of a page.** The `<script>` of a layout cannot name, in `for`, an element a Client Island of the site is for: both would be on the folder's pages, and the build stops. Two folders can name the same element: no page has both.
      - On a site with a [Service Worker](#offline-pages-a-service-worker), the file is stored with the pages of the folder, also when it is loaded later.
      - With Client Island bundling (`experimental-island-bundle`), the JS of a layout is not part of the bundle: it stays a file of the folder's pages, as described here.
      - A folder given to a page function of the site's own does not read `layout.html`, so its `<script>` is not read either (the build warns that the file is there). The JS of those pages is a Client Island of the site, in the site's template.
    - **The layout can also hold the element of a Client Island of the site** (`<x-menu>` above): a file under `src/components/` with its `<script>`. That is the form for JS that pages outside the folder use too. With `for="x-menu"` on that `<script>`, the JS is loaded on the pages that have the element. A Server Island's placeholder (`data-island`) in `layout.html` stops the build.

      ```html
      <!-- my-site/src/components/menu.html -->
      <script type="module" for="x-menu">
      customElements.define("x-menu", class extends HTMLElement {
        connectedCallback() {
          const nav = this.querySelector("nav");
          this.querySelector("button").addEventListener("click", () => { nav.hidden = !nav.hidden; });
        }
      });
      </script>
      ```
    - With a `layout.html`, the standard layout and standard CSS are not used: the layout writes its own HTML (including any skip link), and the folder's `style.css` and the layout's `<style>` style the whole page.
    - A problem stops the build with the file and the line, in the same list as the problems of the Markdown files.
  - **The HTML of `{nav}` and `{pagination}`** is fixed (elements and class names), so that a site's CSS can rely on it:

    ```html
    <nav class="md-nav" aria-label="Pages">
    <ul>
    <li><a href="/docs/">Home</a></li>
    <li><a href="/docs/guide/">Guide</a>
    <ul>
    <li><a href="/docs/guide/links/" aria-current="page">Links</a></li>
    </ul>
    </li>
    <li><span>reference</span>
    <ul>
    <li><a href="/docs/reference/keys/">Keys</a></li>
    </ul>
    </li>
    </ul>
    </nav>
    ```

    ```html
    <nav class="md-pagination" aria-label="Previous and next">
    <a href="/docs/guide/" rel="prev"><span>Previous</span> Guide</a>
    <a href="/docs/reference/keys/" rel="next"><span>Next</span> Keys</a>
    </nav>
    ```

    - `{nav}` follows the subfolders, as nested lists. The folder's own page (`index.md` at its root) is the first entry, beside the others. A subfolder's entry is its own page (`guide/index.md`), with the pages of the subfolder in a list under it. A subfolder without an `index.md` is allowed: its entry is the folder's name as text (`<span>`), without a link. When `reference/index.md` is added, the entry becomes a link with that file's title.
    - The link to the page being read has `aria-current="page"`; the others have no such attribute.
    - **The order.** At each level: the entries with `order` (a subfolder has the one of its own page), by it, then those without, each group by URL. `{pagination}` follows `{nav}`: the page before is the one above, the page after is the next one down, into and out of the subfolders. A page with neither has no `{pagination}` at all (a folder of one page).
    - **Language attributes on non-English pages.** When a folder uses the default English labels on a non-English page (a `layout.html` with a non-English `<html lang>`, or a non-English folder on a site with languages) without `.labels(…)`, Hermet adds `lang="en"` on `<nav>` and on `<span>Previous</span>` / `<span>Next</span>`, and resets `lang="…"` to the page's language on the top-level `<ul>` and each pagination `<a>` (when `<html lang>` is absent or empty, only `<span>Previous</span>` and `<span>Next</span>` receive `lang="en"`). On English pages (`en`, `en-GB`, etc.) and whenever custom `.labels(…)` are provided, no `lang` attributes are added.
    - **What stays the same from release to release**: this HTML (elements and class names; with the `lang` attributes above when default English labels appear on non-English pages), the values of `layout.html`, the class `md-content` of the standard layout, and the names of the layers. The colours, spacing and sizes of the standard CSS can be improved in a release, and so can its accessibility. A site that needs a fixed look writes it in `style.css`.
  - **Which files each form uses:**

    | | `hermet::markdown::page` | a page function of the site's own |
    |---|---|---|
    | `.md` files | used | used |
    | `layout.html` (with its `<style>` and its `<script>`) | used | not used: the build warns that the file is there |
    | `style.css` | used | used |
    | The standard CSS | with the standard layout only | not used |
    | `src/global.css` | used | used |

  - **A page function of the site's own** puts a page in a template of the site: what a page is made of is then the site's Rust (a list of posts by date, a value the layout does not have, a part of the site's own in the page).

    ```rust
    // my-site/src/manifest.rs
    .markdown(hermet::markdown!("content").at("/docs/"), pages::doc::page)

    // my-site/src/pages/doc.rs
    pub struct Doc { title: String, description: String, nav: Markup, body: TrustedHtml }
    hermet::template!(Doc, "pages/doc.html");   // a whole document: <title>{title}</title>, <meta name="description" content="{description}">, {nav}, {body}

    pub fn page(page: &MarkdownPage) -> Doc {   // called at build time, once for each file
        Doc {
            title: page.title().to_string(),
            description: page.description().unwrap_or_default().to_string(),
            nav: Markup::each(page.pages().iter().map(|entry| NavItem { href: Url::local(entry.url()).expect("a path of the site"), title: entry.title().to_string() })),
            body: page.body(),
        }
    }
    ```

    For a standalone image such as `![Lake](/lake.jpg)`, a custom page can use a `Markup` field and call
    `page.body_with_images(|src| (src == "/lake.jpg").then(|| hermet::markdown::Image::new(960, 480).small(420, "/crop.jpg", 300, 300).lazy())).expect("valid image")`.
    The browser selects the small image at viewport widths up to 420 CSS pixels. Both sources have intrinsic dimensions.
    The small source takes one root-relative path. The original alt text and title are preserved.
    Omit `.lazy()` for an image visible on first load. For a wide diagram, `.scrollable("Map")` labels the focusable container and the site supplies the overflow CSS.
    Returning `None` leaves the image unchanged. Inline images, linked images and `page.body()` keep their usual output.

    The values it gets are below (`MarkdownPage`). The order of `pages()`, `previous()` and `next()` is the folder's list, as in 0.12.0, and not the order of `{nav}`.
  - **The folder.** `hermet::markdown!("content")` is a folder of the package, from its root (the folder of its `Cargo.toml`). `.at("/docs/")` says where its pages are served (default `/`; it starts and ends with `/`). Each `.md` file is a page, at the URL of its path: `setup.md` is `/docs/setup/` (written as `docs/setup/index.html`), and `index.md` is its folder's own page (`/docs/`, `/docs/guide/`). Use ASCII letters, digits and `-._~` in each file and folder name. Any other character (a space, a backslash, a letter outside ASCII) stops the build. Relative links such as `../index.md` work within the same Markdown folder tree. Names that start with `.` are passed over. `layout.html` and `style.css` are read at the folder's root, for all its pages (above); in a subfolder they stop the build. Any other file in the folder stops the build: nothing serves it from there. So does a linked directory (a symbolic link to a folder): the folder's files are the ones in it. An image or another file goes in `public/`, and a page links to it with its path (`/images/a.png`).
  - **What a file can say about its page**: a block of TOML at the top, between two lines of `+++`.

    ```markdown
    +++
    title = "Setup"
    description = "Install the tools and make a site"
    order = 2
    draft = false
    +++

    The text of the page.
    ```

    - `title`: for `<title>` and the navigation. Without it, the title is the text of the first `#` heading; a page with neither stops the build.
    - `description`: for `<meta name="description">`. A page may have none (`MarkdownPage::description` is `None`).
    - `order`: a whole number, for the folder's order (below).
    - `draft = true`: the file has no page, and no list holds it. A link to it from another file stops the build, by the file's name (`setup.md`) or by the path its page would have (`/docs/setup/`, `/docs/setup`, `/docs/setup/#install`), unless another file of the folder has that path.
    - The block is optional. Another key, a value of another type and a block that is not TOML stop the build, with the line.
    - A UTF-8 byte order mark at the start of a file is passed over: the block and the first heading are read after it. `source_hash()` is still of the file's bytes as they are on disk.
  - **What is read** is a fixed list, so that what the build accepts does not change with a new release of the parser (pulldown-cmark, whose version Hermet pins): CommonMark, tables, footnotes, and the language of a fenced code block. Nothing else is turned on: `~~a~~`, `- [ ] task`, `$x$` and `## Heading {#id}` stay text.
    - **HTML written in a file stops the build** (`<div>`, `<br>`, `<span>` inside a paragraph), with the file and the line. A page that needs HTML is a page of the site's own (`src/pages/`), with a template.
    - The page is the HTML of the Markdown and nothing else: `<p>`, `<h1>`…`<h6>`, `<em>`, `<strong>`, `<code>`, `<a>`, `<img>`, `<ul>`, `<ol>`, `<li>`, `<blockquote>`, `<pre>`, `<hr>`, `<br>`, `<div class="md-table">` around `<table>` and its parts, `<sup>` and `<section>` for the footnotes. It passes the check of [Trusted HTML](#trusted-html), which the build runs on every page as `hermet::built_html` does.
    - A control character stops the build (a form feed, U+007F; a tab is allowed), in text, code, an image's text or a link's title, also when it is written as a character reference. The message names the file, the line and the character (`U+000C`).
    - A heading has an `id` made from its text, with the `c-` prefix of trusted HTML: lowercase, a space becomes `-`, ASCII punctuation other than `-` and `_` is left out, and every other character is kept, in any script. `## Step 2: Build` is `c-step-2-build`, `## 見出し 一` is `c-見出し-一`. A second heading with the same text gets `-1`, a third `-2`.
    - A code block: ` ```rust ` is `<pre tabindex="0"><code class="language-rust">`, with the text escaped (`tabindex="0"` lets keyboard users scroll a wide block horizontally without JavaScript). The language is letters, digits, `-` and `_` (`c++` stops the build: write `cpp`); what follows it on the line is not read.
    - A table is wrapped in `<div class="md-table" role="region" aria-label="…" tabindex="0">`, so a wide table can scroll horizontally from the keyboard without JavaScript while `<table>` keeps native table semantics (`aria-label` is the plain text of its non-empty header cells joined by `, `, or `Table` when every header cell is empty). The alignment of a column (`:--`, `:-:`, `--:`) is a class on its cells, `align-left`, `align-center` or `align-right` (a page's policy has no inline styles). A cell of the head is `<th scope="col">`.
    - Footnotes: `[^note]` is a numbered link to the note (`<sup id="c-fnref:1"><a href="#c-fn:1" role="doc-noteref">1</a></sup>`), and the notes are a list at the end, in a `<section class="footnotes" role="doc-endnotes" aria-labelledby="c-fn:label">` named by `<div id="c-fn:label" role="region" lang="en" aria-label="Footnotes" aria-hidden="true"></div>` (so the notes inherit the page's language), each with a link back (`<a href="#c-fnref:1" role="doc-backlink" lang="en" aria-label="Back to reference 1"><span aria-hidden="true">↩︎</span></a>`). Names are compared without regard to case, as the parser does (`[^Note]` and `[^note]` are one note). A note written and never referenced stops the build, and so does a note written twice, with the lines of both.
    - An image is a file of the site by its path from the root (`![A cat](/images/cat.png)`), with its text as `alt` (as plain text: an image or a link inside that text is part of the `alt`, as CommonMark has it). A relative path or another site's image stops the build. A page loads images from the site alone, and only when its policy has `img-src 'self'`: the site names images of `assets/`, or declares `images = ["self"]` ([Web app manifest and icons](#web-app-manifest-and-icons)).
  - **Links**, each checked when the page is written:

    | Written in the file | Written in the page |
    |---|---|
    | `[a](#install)`: a heading of this page | `#c-install` |
    | `[a](setup.md)`, `[a](../guide/links.md#install)`: a file of the folder, and one of its headings | `/docs/setup/`, `/docs/guide/links/#c-install` (an id outside ASCII is percent-encoded) |
    | `[a](/docs/setup/#install)`: a page of the folder by its URL | `/docs/setup/#c-install` |
    | `[a](/about)`, `[a](/about#team)`: another path of the site | as written |
    | `[a](https://example.com/)` | as written |

    "As written" keeps the URL's characters, except a space and a letter outside ASCII, which are percent-encoded: `[a](https://ja.wikipedia.org/wiki/東京)` is `https://ja.wikipedia.org/wiki/%E6%9D%B1%E4%BA%AC`, and `![a](</図 1.png>)` is `/%E5%9B%B3%201.png`. A `%` already in the URL is kept.

    A link to a heading the page does not have, to a file the folder does not have (or a draft), out of the folder, to a file that is not Markdown by a relative path, or of another kind (`http://`, `mailto:`) stops the build, with the file and the line; for a heading, the message lists the headings the page has. A link to another path of the site is not checked here (a page of the Worker, a file of `public/`).
  - **Every problem at once.** The build reads every file before it writes a page, and the message lists every problem of every file, each with its path and, where it has one, its line: `content/setup.md:12: the link names #instal, and guide/links.md has no heading of that id (its headings are #links, #install)`. Nothing is applied when one is found: the pages of the build before stay as they were.
  - **The values a page function of the site's own gets** (`MarkdownPage`): `title()`, `description()`, `url()`, and `body()`, the converted HTML as a `TrustedHtml` (a template's `{field}` takes it as element content). `body_with_images(…)` returns `Result<Markup, String>` for a custom layout of standalone images. The build checks that the small image exists too. `pages()` is the folder's list of pages, for a navigation or a list of posts, and `previous()` and `next()` are the pages before and after this one in it. Each page of the list (`MarkdownEntry`) has `url()`, `title()`, `description()`, `order()`, `source()` (the file, from the folder: `guide/links.md`) and `source_hash()` (the SHA-256 of the file as it is on disk, in hex).
    - **The folder's order**: the pages with `order`, by it, then those without, each group by URL. A folder's `index.md` comes before the pages in it.
  - **The trailing slash, and a renamed file.** A page's URL ends with `/`: Static Assets answers `/docs/setup` with a 307 to `/docs/setup/`. The next build removes the old generated file. Use relative Markdown links such as `setup.md#install` within the folder so a rename breaks the build until you update the links. An unmatched site path such as `/docs/setup/#install` can also belong to a Worker route or public file, even under the folder's prefix. Hermet leaves it unchanged, so it can return 404 after a rename.
  - **The CSS with a page function of the site's own** is the template's `<style>`, `src/global.css`, and the folder's `style.css` if it has one. The converted HTML has none of the classes of the site's templates, so the template styles it from an element of its own that holds it (`<main class="doc">{body}</main>` with `.doc h2 { … }` in its `<style>`). The classes the conversion writes (`md-table`, `align-right`, `footnotes`, `language-rust`) keep their names, as the classes of `global.css` and of `style.css` do: style them there (`.align-right { text-align: right; }`). The standard CSS styles them on the pages of the standard layout.
  - **`hermet dev`** builds again when a file of the folder changes: a Markdown file, `layout.html` or `style.css`.
  - **The routes.** A page of the folder at a URL another route of the Worker answers (a page, a GET API) stops the build, as for `.prerender_each(paths)`. Two files for one URL (`a.md` and `a/index.md`) stop it too, and so does a URL another generated page has.
  - **Nothing of it is in the Worker.** In the Worker's build, `App::markdown` keeps neither the folder nor the function, and the templates only that function uses are left out with it. The standard page keeps nothing there either: no layout, no CSS, no navigation. The parser is a dependency of the build machine alone. `sitemap.xml` lists the pages when the mode declares its public origin, and each page names its canonical URL.
  - **Coloring code blocks** is the site's, in the post-processing step of static generation (`[package.metadata.hermet.prerender] assemble`): the pages are written, then the command named there edits them in `HERMET_PRERENDER_OUT`, and then the checks run.

    ```toml
    # my-site/Cargo.toml
    [package.metadata.hermet.prerender]
    native = "my-site"
    assemble = ["my-highlighter", "--classes"]   # a program of your choice; it is run in the site's folder
    ```

    - The command finds each `<pre tabindex="0"><code class="language-…">` in the HTML files under `HERMET_PRERENDER_OUT` (or `<code class="language-…">` inside `<pre>`), and puts the parts of the code in elements with classes: `<span class="hl-keyword">fn</span>`. The text is HTML already (`&lt;`, `&amp;`): change only where elements go.
    - The colors go in `src/global.css`, or in the folder's `style.css`, by those classes (`.hl-keyword { color: #a626a4; }`). Their class names keep their names, so a class the command writes is the one the CSS names.
    - **Use classes, not `style="…"`.** The page's policy allows styles by hash alone, so a browser ignores a `style` attribute, and the checks after the step do not look for one: the page passes the build and shows no color.
    - A highlighter that writes its own stylesheet, a `<link>` or a `<style>`, changes what the page's policy allows: its rule in `_headers` then needs the stylesheet's hash or `'self'` too, which the step writes. Putting the colors in `global.css` needs neither.
    - The same applies to a page that `hermet::built_html` checked, or to any generated page with a `<pre><code class="language-…">`.
  - **On a site with languages**, the folder has a folder per language: see [A folder of Markdown](#serving-a-site-in-its-languages) in the languages of a site. `App::markdown` is checked with the render program in the site's own package; a render package of its own (`examples/guide`) keeps its own conversion. A site that needs Markdown beyond the list above keeps a render program of its own: that form stays.
  - The sample is `examples/markdown`: three folders on one site, and a page that is not from Markdown. `content/notes/` holds Markdown alone (the standard page, with a subfolder without an `index.md`); `content/blog/` has a `layout.html` (with a `<style>` and a `<script>` of its own, and the element of a Client Island, `src/components/menu.html`) and a `style.css`; `content/docs/` is given to a page function of the site's own (five pages, with a draft that is not generated), and has a `style.css` too. `node tests/markdown.mjs` generates them with `hermet build` and checks the pages, their links, `{nav}` and `{pagination}`, `sitemap.xml`, the CSS and the policy of each page, the layout's own CSS, its Client Island and its own `<script>` (the JS on the pages of that folder alone, allowed by their policy alone; the policy of every other page as it was), that the Worker's Wasm has nothing of them, what stops the build (a link to a heading no page has, HTML in a file, a key the block at the top does not have, a `<script>` of `layout.html` for an element a Client Island of the site is for, an unknown value and a value after `</body>` in `layout.html`, a rule in its `<style>` for a class the file does not have or with the name of a class of `global.css`, `url(…)` and `@import` in `style.css`, a `@keyframes` of `style.css` with the name of one of the layout), a folder of more than 100 pages, and `css = "external"`. It runs in CI. `node tests/browser.mjs` opens the pages in Chromium, served by `hermet dev` under their policy: the layout's CSS applies, the Client Island's button hides and shows the navigation, the JS of the layout's `<script>` runs from its file, and the other pages load no script and do not let that file run under their policy. `examples/offline` has two folders with a `style.css` each, and two with a `<script>` in their `layout.html` (one loaded with the page; one loaded later, which loads a module of the site, on a page that also has a Client Island of the site loaded later): its browser test checks the CSS and the JS of the stored pages offline, across a deploy that changes one folder's file and one that removes it.
- **The render program in a package of its own** (`examples/guide`): the code that renders the pages (Load, templates, CSS) is kept out of the production Worker's Wasm. The pages need not be in the production manifest. This is the form `examples/guide` uses (an index and three pages), and its shape is not final.

  The minimal setup is the two files below. The render package belongs to the same Cargo workspace as the site (static generation runs `cargo run -p` in the site's folder). **The site (the production Worker) does not need the render package in its `[dependencies]`**; because it is not a dependency, the rendering code stays out of the production Wasm.

  ```toml
  # my-site/Cargo.toml (the production Worker): two changes to what hermet new wrote, which names the site itself. [dependencies] stays hermet and worker
  [package.metadata.hermet.prerender]
  native = "my-site-render"     # only the name of the render package is allowed here (no commands or arguments)

  # add the render package to the [workspace] that hermet new wrote
  [workspace]
  members = ["render"]
  ```

  ```toml
  # my-site/render/Cargo.toml (the render package: an ordinary program that runs on the build machine)
  [package]
  name = "my-site-render"

  [dependencies]
  hermet = { … }

  [build-dependencies]
  hermet-build = { … }          # build.rs calls hermet_build::run_static()
  ```

  ```rust
  // my-site/render/src/main.rs. Templates and CSS go under this package's src/
  let out = std::path::PathBuf::from(std::env::args().nth(1).unwrap());       // temporary directory passed by static generation
  hermet::write_prerendered(&out, hermet::generated!(), "/guide/a/", &frame)?;
  ```

  - If the package named in `native` is not in the workspace, Cargo reports `package(s) … not found in workspace` and generation fails (add the render package to the workspace `members`).
  - To put the site inside a parent folder's workspace (as `examples/guide` is in this repository's workspace), list both the site and the render package in the parent's `members` and delete `[workspace]` from `my-site/Cargo.toml`. Otherwise Cargo finds `my-site`'s own `[workspace]` first and cannot see the render package listed in the parent (the same error as above).

  - Static generation runs `cargo run --locked -p <name> -- <temporary directory>`. Post-processing (`assemble`), checks, and applying the output are the same in both forms.
  - `hermet::write_prerendered` writes the same HTML and the same header rules (CSP and so on) as the Worker would answer the page with.
  - Static Assets serves the generated URLs; for any other URL the Gate returns 404 because no route matches.
  - `{hermet:head}` and the CSP are built from the render package's templates and CSS (`hermet_build::run_static()`; the package has no Cloudflare configuration). Server Island placeholders (`data-island`) are not allowed, since the Gate does not run. The files of `assets/` are not supported in the render package yet (the build fails).
  - **Client Islands and modules of the render package.** A component of the render package with a `<script>` is a Client Island as in a site's own package, and a `.js` file in the render package's `src/modules/` is a module: the same checks, the same names (`/assets/<name>.<hash>.js`), the same `<head>` and policy. The render package is built for the build machine and has no public folder, so its build puts the files into the generated code and `hermet::write_prerendered` writes them into the temporary directory with the pages. They are served with the one-year cache of `/assets/*`, and the site's Service Worker, when it has one, stores them as it stores the JS the Worker build writes.
  - **A module made at build time** (`hermet::built_modules`): data that exists only once the pages are read, such as a search index made from their text, has no file in `src/modules/`. The render program hands it over as a module, before it writes the first page, and writes every page with what it gets back:

    ```rust
    // render/src/main.rs
    let index = format!("export const pages = {json};\n");            // made here, from the pages
    let generated = hermet::built_modules(hermet::generated!(), &[("search-index", &index)])?;
    for (url, page) in &pages {
        hermet::write_prerendered(out, generated, url, page)?;
    }
    ```

    The module is written as `/assets/search-index.<hash>.js`, joins the import map with its `integrity`, and is allowed in every page's policy by its hash, as a file in `src/modules/` is; a Client Island loads it where it is used, with `const { pages } = await import("search-index")`. It is checked the same way (its name; no static `import`; not the name of another module or of a Client Island's file). Every page still has the same policy, so the page rules of `_headers` fold as before, and nothing is written into `_headers` by hand. A page written with another `Generated` than the first one stops the render program. `hermet::built_modules` works in a site's own render program too (`App::new` takes what it returns), for the generated pages.
  - The check site `examples/search` has both: a search box that is a Client Island of its render package, and the index it reads (`tests/search.mjs` opens it in Chromium, online and offline, and again after a note is added).
  - **HTML made at build time** (`hermet::built_html`): a render program that converts its pages from another source (Markdown, for example) hands the converted HTML to the template as a value. `built_html` checks it against the allowlist of [Trusted HTML](#trusted-html) and returns a `TrustedHtml`, which a template's `{field}` takes as element content without escaping.

    ```rust
    struct GuidePage { title: String, body: hermet::TrustedHtml }
    hermet::template!(GuidePage, "pages/guide.html");

    let body = hermet::built_html(converted)?; // Err names what did not pass
    hermet::write_prerendered(out, hermet::generated!(), url, &GuidePage { title, body })?;
    ```

    `built_html` checks one page and returns at the first thing it refuses. A render program that stops at the first `Err` shows one page a build. To see every page that does not pass in one build, check them all before the first is written, and stop with the list:

    ```rust
    let mut passed = Vec::new();
    let mut refused = Vec::new();
    for (url, title, body) in pages {
        match hermet::built_html(body) {
            Ok(body) => passed.push((url, title, body)),
            Err(why) => refused.push(format!("  {url}: {why}")),
        }
    }
    if !refused.is_empty() {
        return Err(format!("{} pages do not pass the trusted HTML check:\n{}", refused.len(), refused.join("\n")));
    }
    ```

    Each line names a page and the first thing refused in it, which is enough to see what the conversion has to rewrite. `checked` in `render/src/main.rs` of `examples/guide` is this.

    It is the check HTML read from D1 and KV passes, with the same list. Only a render program has `built_html` (the Worker's Wasm does not: there, `Shared` stays the one source of `TrustedHtml`). When the render program is in the site's own package and a page's `load` calls it, that `load` is marked `#[hermet::build_time]` (see the render program in the site's own package, above). It changes nothing in the HTML. What a converter writes outside the list is fitted before the call. Hermet does the part every converter needs, the `c-` prefix on each `id` and on each link to it (`hermet::collect_content_ids` and `hermet::rewrite_content_anchors`, below). The rest is the render program's: a relative URL becomes a same-site path, and an attribute that is not in the list is dropped. `for_allowlist` in `render/src/main.rs` of `examples/guide` does that for what fhl 0.8.0 writes on the sample's pages. Converted HTML is not expected to pass as it is: in the footnotes fhl 0.8.0 writes, for example, the ids and the links pass once prefixed and the `role` attributes pass as written, but the character references `&#160;` and `&#x21a9;&#xfe0e;` are not in the list, and the render program writes them as `&nbsp;` and as the characters. The sample has a page with footnotes (`content/guide/sample/footnotes.md`). On a site that is already published, the prefix changes the address of each heading (`#install` becomes `#c-install`), and links from other sites to the old address no longer reach it.

    **The `c-` prefix on ids and links** (`hermet::collect_content_ids`, `hermet::rewrite_content_anchors`): a converter writes `<h2 id="setup">` and `<a href="#setup">`, and trusted HTML takes an `id` that starts with `c-`. Collect the ids of every page first, then rewrite each page; the result goes to `built_html`. Like `built_html`, only a render program has the two functions.

    ```rust
    // ids_by_page: BTreeMap<String, BTreeSet<String>>, the ids of each page under its path ("/guide/setup/")
    let ids_by_page = pages.iter().map(|page| (page.path.clone(), hermet::collect_content_ids(&page.html))).collect();
    for page in &pages {
        let anchored = hermet::rewrite_content_anchors(&page.html, &page.path, &ids_by_page)?; // Err: two ids that become one
        let body = hermet::built_html(anchored)?;
        // …
    }
    ```

    - An `id` gets `c-` before it. One that starts with `c-` already is left as it is, so running the function on its own result changes nothing. If a page has two ids that become the same one (`x` and `c-x`), the function returns an error that names the page and the ids.
    - A link inside the page (`href="#setup"`, also when the converter wrote the fragment percent-encoded) becomes `#` and the `id` as written on the element: `#c-setup`, `#c-見出し`. Trusted HTML takes such a link as the `id` itself, not percent-encoded.
    - A link to a heading of another page (`href="/guide/setup/#install"`) is rewritten when `ids_by_page` has that path and the page has the `id`. The fragment is percent-encoded where it is not ASCII (`/guide/setup/#c-%E8%A6%8B…`: a link with a path is ASCII in trusted HTML, and a browser decodes the fragment to find the heading). The path and a query before the `#` stay as written; the query is not part of the page's name.
    - The page a path names is the one under that path in `ids_by_page`, character for character. When there is none, it is the page Static Assets sends that address to with a 307, so a link written without the trailing slash (`/guide/setup#install`, which becomes `/guide/setup#c-install`) leads to its heading too:

      | The page is at | Also read as that page |
      |---|---|
      | `/guide/setup/` (the file `guide/setup/index.html`) | `/guide/setup`, `/guide/setup/index.html`, `/guide/setup/index`, `/guide/setup.html` |
      | `/guide/setup` (the file `guide/setup.html`) | `/guide/setup/`, `/guide/setup.html`, `/guide/setup/index.html`, `/guide/setup/index` |

      A site with pages at both `/b` and `/b/` keeps them apart: each path is its own page, `/b.html` is the page at `/b`, and `/b/index.html` and `/b/index` are the page at `/b/`, as Static Assets answers them. The same holds for a link to the page itself (`/guide/a#x` on the page at `/guide/a/`). The path is compared as written: it is not percent-decoded, and a path with a repeated `/` is not looked for under another spelling. (Checked against the asset worker of Wrangler 4.172.1, 2026-12-11.)

      **A generated page that does not go through this function**, at another spelling of one that does: when the site has `/b` from a template (its ids keep their names) and `/b/` from converted content, put `/b` in `ids_by_page` as well, with an empty set (the entry `("/b".to_string(), BTreeSet::new())`). The path `/b` then names that page, and a link to it (`/b#x`) stays as written. Without the entry, `/b` is read as the page at `/b/` and the link becomes `/b#c-x`, which the template's page does not have.
    - Every other link stays as written: a fragment the page does not have, a page that is not in `ids_by_page` (`/about#team`, a page Hermet renders with its own ids), another site, a relative path. Make relative links same-site paths before the call. A fragment alone that is left as written (`#top`) is then refused by `built_html`, because it does not start with `c-`. `built_html` checks the form of a link, not that the page has the `id`: `#c-missing` passes. The check of the finished pages warns about it, and about a link to another generated page left as written because that page does not have the `id` (`public.fragment`, above).
    - Nothing else in the HTML changes, and nothing is checked here: an `id` with a character trusted HTML refuses (a space, a quote) gets its prefix and `built_html` refuses it, with the reason.
    - A site of one page can pass an empty map: a page's links to itself, written without a path (`#setup`) or with its own (`/guide/setup/#setup`), are read against the page itself.
    - The check is `examples/guide`: its footnotes page has headings in Japanese, with an emoji and in Devanagari, and `tests/footnotes.mjs` selects each link in Chromium, inside the page and with the page's path, and arrives at the heading.
  - Files served at fixed URLs that `public/` does not take (`/sw.js`), or that the generation itself produces, are placed in the temporary directory by your post-processing step (`assemble`) or the render program. Hermet adds `img-src 'self'` and `manifest-src 'self'` from the declarations in Cargo.toml (see [Web app manifest and icons](#web-app-manifest-and-icons)). Any other CSP directive the pages need for such a file is added by you, to that page's rule in `_headers` (Hermet's CSP starts from `default-src 'none'`). For a Service Worker, declare it instead: Hermet then writes the file and the directives ([Offline pages](#offline-pages-a-service-worker)). `render/src/main.rs` in `examples/guide` is an example.
  - In `examples/guide`, the production Wasm went from 703,467 to 678,510 bytes (241,315 to 234,523 bytes gzipped), and the template markers, the template's `<meta>`, and the CSS disappeared from the Wasm.
  - The sample is `examples/guide` (the `render/` package converts the Markdown bodies with fhl and renders the templates with each body as a value, through `hermet::built_html`; the content is three pages copied from the learn-workers-rs guide and one page with footnotes written for the sample; no Node.js involved). It is configured in `cloudflare.rs`: generate it with `hermet build`.
- **Place HTML your site has finished itself**: without `prerender`, HTML that your own build has finished can go to the same destination (`.hermet/public`). In static generation's post-processing step, write the HTML to `HERMET_PRERENDER_OUT` and add a rule for its URL (including `content-security-policy`) to `HERMET_PRERENDER_OUT/_headers`. Only output that passes the same checks as prerendered pages is applied. This path does not require conversion to `TrustedHtml`.
  - Headers come only from `_headers` (the Gate does not run). Server Islands, sessions, middleware, and `only_for` have no effect on static pages.
- **Render on request**: pages and Server Islands that Hermet renders on request use the site's templates and escape interpolated values according to context. Rendered output of shareable pages is cached as configured.
- **HTML fragments from external sources**: to insert externally sourced data into a template as an HTML fragment, use the `TrustedHtml` check, for example when rendering article bodies imported into D1 as HTML (see [Trusted HTML](#trusted-html) below).
- **What trust is based on**: who controls the input and the generation process, not where the output is stored. Markdown that the site maintains, and what its converter produces, need no check, because the site is responsible for that process (a render program can still have it checked, by giving it to the template through `hermet::built_html`). If you pass through raw HTML from external input, a check is required even at build time. A CSP can restrict script execution, but it does not guarantee that HTML contains only the links and forms you intended.
- **What goes in the Wasm**: the Wasm holds logic such as rendering and checks; files to be served stay outside it as a rule (Client Island JS is also served by Static Assets). A fixed file at a fixed URL (`/robots.txt`, `/favicon.ico`) goes in `public/`, which Static Assets serves too. The exception is small text the code builds, such as a `robots.txt` that names the site's URL: `Api::get(bundled(…), …)` serves it from the Wasm (`examples/law/src/feeds.rs`).

### Trusted HTML

If the database holds pre-converted HTML (article or statute bodies), read it with `Shared::first_html`. The column is checked against an allowlist on every read and, if it passes, becomes `TrustedHtml`. It can be interpolated, unescaped, only in element-content position in a template. `Shared::kv_html` does the same for a value of a shared-data KV, and `hermet::built_html` for HTML a render program made at build time (static generation). All three use one list.

```rust
let row: Option<(Row, TrustedHtml)> = shared.first_html("DB", "SELECT name, details_html FROM products WHERE id = ?", &[id.into()], "details_html").await?;
```

- Only body-content tags, and for each tag only its allowed attributes, pass. `href` must be a same-site path, an https URL, or `#c-…`, and `id` must start with `c-`. The only character reference allowed inside `href` is `&amp;` as a query separator (`?id=1&amp;art=2`). A same-site path may contain `:` (`/articles/2026:01`).
- **Classes in the fragment.** The check accepts class names made of ASCII letters, digits, `-` and `_`, separated by single spaces. Hermet inserts the names unchanged. Any matching CSS on the page can style the fragment, including a local rule if the fragment uses the class name the build generated. For example, if `src/global.css` defines `.wide`, it also styles `<p class="wide">` in an imported article. To avoid accidental matches, give imported classes a distinct prefix such as `article-` when converting the content. The prefix is optional.
- IDs starting with `c-` are reserved for `TrustedHtml` content. Use other IDs in templates and Client Islands. The page's JavaScript can reach an element by its `id`, so an `id` in the content could take the place of an element a template or a Client Island looks for (DOM clobbering); the prefix keeps the two apart. For HTML from a converter, `hermet::rewrite_content_anchors` adds the prefix to each `id` and to each link to it (**The `c-` prefix on ids and links**, under static generation above). A fragment alone (`#…`) is allowed only for a `c-` id, so a link from the content to an id of a template or a Client Island is written with the page's path, also on that page itself: `/about#team`, not `#team`.
- After `c-`, an `id` may hold anything but what is listed here: whitespace, control characters, `"` `'` `<` `>` `&` `` ` ``, the characters that change the direction of text (U+061C, U+200E, U+200F, U+202A to U+202E, U+2066 to U+2069), `%` and `:~:`. It cannot be empty. So a heading as people write it gives an `id` that passes, in any script: with an emoji (`c-お問い合わせ-☎️`), a combining mark (a voiced sound mark, a Devanagari virama, an accent), or a footnote's colon (`c-fn:1`). A link to a place on the page is `#` and that `id`, written with the same characters (`href="#c-fn:1"`, not percent-encoded), so every `id` can be linked to. `%` and `:~:` are refused because a browser reads them in a link as something else than the `id` (`Url::fragment`, for a link in a template, takes them and encodes them). Until 2026-12-08 the rest was letters and digits of any script and `-` `_` `.` `:`.
- `aria-label` is allowed on every tag, as `title` is (text; `<section aria-label="Footnotes">`).
- `<img>` is allowed: `src` is a same-site path starting with `/` (a page loads images from the site alone, and only when its policy has `img-src 'self'`: the site names images of `assets/`, or declares `images = ["self"]`, see [Web app manifest and icons](#web-app-manifest-and-icons)), `alt` is required (`alt=""` for a decorative image), and `width`, `height` (digits) and `title` may be given. Nothing else: no `srcset`, no `loading`.
- `role` is allowed with four values, each on its own tags: `doc-noteref` (the link to a note) and `doc-backlink` (the link back from a note) on an `<a>` that has `href`, `doc-endnotes` (the section of notes) on a `<div>` or `<section>`, and `region` (a named scrollable region such as a wrapped Markdown table) on a `<div>`. They tell a screen reader what the element is. No other value and no other tag passes. The check is of the HTML's form: whether a role describes the content well is for the author to see.
- `tabindex` is allowed with `"0"` only, and only on `<div>` and `<pre>`, so a scrollable table wrapper or code block can be focused and scrolled from the keyboard without JavaScript. No other value and no other tag passes.
- The `c-` id rules, `aria-label`, `<img>`, and the three footnote `role` values were added on 2026-12-06, and `role="region"` on `<div>` and `tabindex="0"` on `<div>` and `<pre>` were added for scrollable Markdown tables and code blocks; all apply to HTML read from D1 and KV as well: HTML that passed before still passes, and stored HTML may now use them.
- If the check fails, the page returns 500 and is not cached. To check content ahead of time from an import tool, use the `hermet-check-html` command.

```sh
cargo run -p hermet-syntax --bin hermet-check-html < body.html
```

### Islands

| | What it holds | Examples from the shop |
|---|---|---|
| Server Island | Per-user data, streamed after the shared HTML | Recommendations, recently viewed products |
| Client Island | Client-side JS (a custom element) | Quantity counter, table of contents, "Add to cart" |
| Both | Both of the above. Not a new kind | Cart count (in the cart and the header) |

Components and parts that are not registered as Islands (`badge.html`, `pages/product_list/row.html`, and so on) are simply part of whatever renders them: the page's shared HTML when its Load does. A component is a Server Island when a page's or a layout's template wires it in `islands { … }`; that, not the file name, is where to look for per-user data.

### Server Islands

```rust
use hermet::context;

// What it returns is a fragment without placeholders of its own (nothing would wire them)
pub async fn render(ctx: context::ServerIsland) -> Result<CartView> {
    let greeting = match ctx.session() {
        Some(s) => format!("{}'s cart", s.user.id),   // session.user (who) and session.member (which member type)
        None => "Guest cart".to_string(),              // not logged in
    };
    let count = cart::items(ctx.bindings(), ctx.session()).await?.len();
    Ok(CartView { greeting, count })
}
```

`ctx` has what an Island may use, and nothing else:

| Method | What it gives |
|---|---|
| `ctx.session()` | `Option<&Session>`: the logged-in user, or `None` for a guest |
| `ctx.identity()` | `Option<&AccessIdentity>`: the person [Cloudflare Access](#pages-forms-and-apis-for-people-let-in-by-cloudflare-access) let in to a page with `cloudflare_access`, or `None` on any other page |
| `ctx.params()` | the values of the page's route (`{id}` and so on) |
| `ctx.bindings()` | the site's D1, KV, R2, secrets and variables |
| `ctx.shared()` | the shared data, read only (`&Shared`, as on a page) |
| `ctx.cookie(name)` | a cookie of the request |
| `ctx.login_url()` | the login page, with this page in `?next=` |
| `ctx.query()` | only on `context::ServerIslandWithQuery`, for an Island registered `with query(…)` (below) |
| `ctx.locale()` | only on `context::ServerIsland<Lang>` (and `context::ServerIslandWithQuery<Lang>`), on a site with languages: the language of the page ([Serving a site in its languages](#serving-a-site-in-its-languages)) |

Wire it in the declaration of the template that holds its placeholder (`data-island="cart"`), on the page or in the layout: `hermet::template!(ProductView, "pages/product.html", islands { "cart": cart::render });`. The manifest does not mention it.

**GET entry points (Server Islands, `Api::get`, a WebSocket route's function) cannot change sessions or purge.** Their contexts (`context::ServerIsland`, `context::ApiGet`, `context::LoggedInApiGet`, `context::AccessApiGet`, `context::WebSocket`) offer only `bindings()`, `shared()` and `cookie()` of what forms get, and those of `Api::get` at `shared(…)` and `bundled(…)` less. Session operations (`sessions()`) and shared-cache purge (`purge()`), which forms (`context::Form`, `context::AccessForm`) and `Api::post` (`context::ApiPost`, `context::LoggedInApiPost`, `context::AccessApiPost`) have, are absent. A GET can arrive merely because a logged-in user followed a link on another site (the session cookie is `SameSite=Lax`, so it is sent on navigation). Making those calls impossible at the type level ensures that following a link can never log someone out, revoke a session, or purge the cache.

- Read the logged-in user from `ctx.session()`. It is an `Option<&Session>`, and in an API at `logged_in(…)` or `only_for(…)` a `&Session`: a guest is answered 401 before that handler.
- Writes to D1 and KV are not blocked by types. **Recording that a page was opened (view history and the like) is fine in a GET. Operations that require the user's intent, such as purchases, contract changes, or granting permissions, belong in a form or `Api::post`.**
- A helper called from both POST and GET handlers should take the part it uses (for example `&Bindings` from `ctx.bindings()`), not `&Deps`.

Islands do not wait for the Shared Renderer entrypoint, so a cache miss does not delay them: they start as soon as the session has been read, which the Gate does before it requests the page (a page with `only_for`, `redirect_with` or HTML per member type) or while it requests it (any other page). As a result they can also start when the page turns out to be a 404. Their output is discarded in that case, but any writes they perform still happen, so an Island that writes must check for itself that its target exists. (On a page that reads the session while it requests the page, a response other than 200 that arrives before the session has been read starts no Island.)

When an Island returns an error or does not finish in time, "Could not load." is shown in its place. The other Islands and the rest of the page are delivered as usual. When the session cannot be read on a page that reads it while it requests the page, the page is delivered and every Island of it shows "Could not load.". The timeout is 5 seconds from when the Gate starts that Island. You can change it for the whole app:

```rust
App::new(hermet::generated!()).island_timeout(std::time::Duration::from_secs(3))
```

- The log distinguishes the two cases: an error is logged as `island <name>: <error>`, and a timeout as `island <name>: timed out after <milliseconds> ms`.
- **After a timeout, outbound requests and writes that the Island already issued may still complete** (they cannot be cancelled). Do not take the failure message to mean that no write happened.
- If the shared HTML itself is slow, the failure message also arrives after it (the timeout bounds how long the Island's result is awaited).

#### Passing the page's query to a Server Island (`with query(…)`)

A page's HTML never depends on the query (`?sort=…`, `?page=…`): the Shared Renderer gets the path alone, so one cached copy serves every query. A Server Island runs in the Gate, per request, and can receive the names of the query it declares:

```rust
// The page's template: the Island of data-island="articles" receives sort and page, and nothing else of the query
hermet::template!(TagView, "pages/tag.html", islands {
    "articles": crate::components::tag_listing::render with query("sort", "page"),
});

// ServerIslandWithQuery has query(), and the result is an Option: None leaves the placeholder as the Shared Renderer rendered it
pub async fn render(ctx: context::ServerIslandWithQuery) -> Result<Option<TagListing>> {
    let view = View::from_query(ctx.query().get("sort"), ctx.query().get("page"));   // anything not understood is the default
    if view == View::DEFAULT {
        return Ok(None);   // the default view is already in the page: cached, and there without JS
    }
    listing(ctx.shared(), ctx.params().require("tag")?, view).await
}
```

- **Render the default view in the page, and let the Island replace it only when the query asks for something else.** Put the default content (first page, default order) inside the placeholder, from the page's Load: it is cached, costs no read on the most common visit, and is what a browser without JS (or a crawler that runs none) sees. A listing rendered only by the Island would be read from the database on every visit and be invisible without JS (an Island's HTML arrives hidden and Hermet's script moves it into place).
- **`ctx.query()` holds only the declared names** (so does the `Query` argument). `utm_source` and the like are not in it. (This is about the query: `ctx.login_url()`, which any Island of the page can call, carries the page's whole path and query in `?next=`, so that logging in returns to the same URL.) The query is read pair by pair: the value of an undeclared pair is never decoded, and a declared pair that is broken (bad `%xx`, not UTF-8) or whose value is over 2,048 bytes has no value (it is dropped, not cut). A query over 8,192 bytes is not read. Nothing here answers 400: an Island is part of a page, and the page still opens. The first pair of a repeated name decides, as `URLSearchParams.get` reads it: if that one is broken or too long, the name has no value.
- **The query is available only inside that Island.** The rest of the page is the same whatever the query, so anything that shows the query (a heading with the search words, a form that keeps its value: `<input name="q" value="{q}">`) belongs in the HTML the Island returns. Values go through the template's escaping like any other.
- **Build links with `Url::with_query`**: `Url::local("/tags/d1")?.with_query(&[("sort", "oldest"), ("page", "2")])` percent-encodes each name and value, so a value holding `&`, `=` or `#` stays one value. Leave default values out so the default view links to the plain path (the cached page, with no Island work).
- Mistakes stop the build at the entry: `with query()` without names, a name twice, an empty name; a function that takes `context::ServerIsland` under `with query(…)`, or one that takes `context::ServerIslandWithQuery` without it.
- **Which to use**: a path segment (`/tags/{tag}`) for what should be cached and shared; the query with a Server Island for results, orders, pages and filters that a URL names and a page load may show; an `Api::get` called from a Client Island to change what is shown without loading a page (search as you type, a panel read when opened). `examples/knowledge-base` has all three.

### Client Islands

A Client Island is a component (a file under `src/components/`) with HTML and a single `<script type="module">`. The JS is extracted as an asset and its hash is added to the CSP. Cloudflare Static Assets serves the JS ahead of the Gate, and Hermet adds the public directory to the configuration of a site with Client Islands (see [Serving the JS](#serving-the-js-one-file-per-client-island-default-or-a-single-bundle) below).

- **Shadow DOM** (`<template shadowrootmode="open">`): styles inside do not leak into the page. (No sample uses it now.)
- **Light DOM** (no DSD): for Islands that work with other elements on the page, such as body headings or the selection, or that send a value with the form around them. Its `<style>` is scoped to the file like any other component's (see [Styles (CSS)](#styles-css)); select an element that the JS creates from the Island's own class, as `.toc ol` (examples in the shop: `toc.html`, and `counter.html`, a form-associated custom element).

**Placing a Client Island on a page**

The HTML part of the component's file is a template. Write a view type in Rust, bind it with `hermet::template!`, and put it into the page's view as `Markup`. The page template gets a `{…}` placeholder for that `Markup`. "Add to cart" in `examples/shop` looks like this:

```html
<!-- src/components/buy.html: {id} and {counter} are interpolated like in any other template -->
<x-buy>
  <form method="post" action="/cart/add">
    <input type="hidden" name="product_id" value="{id}">
    {counter}
    <button type="submit">Add to cart</button>
  </form>
</x-buy>
<script type="module">
customElements.define("x-buy", class extends HTMLElement {
  connectedCallback() { /* on submit, fetch(hermet.siteUrl("/api/cart"), …); without JS, the form submits normally */ }
});
</script>
```

```rust
// src/components/mod.rs: the only Rust is the view type
pub struct BuyForm {
    pub id: String,
    pub counter: hermet::Markup,   // another Client Island (the quantity counter) nested inside
}
hermet::template!(BuyForm, "components/buy.html");

// src/pages/product.rs: put it into the page view as Markup (product.html contains {buy})
let buy = Markup::of(&BuyForm { id: p.id.clone(), counter: Markup::of(&CounterView { label: "Quantity" }) });
```

- Unlike a Server Island, a Client Island is not registered anywhere: not in the manifest, not in a template's `islands { … }`. The Shared Renderer entrypoint renders its HTML along with the page. (It becomes part of the cached HTML, so do not put per-user values in it; those are rendered by Server Islands.)
- **`hermet.siteUrl("/api/cart")` is the URL of a path of this site.** There is nothing to import. On a site at the root of its host it returns the path as it is, and on a site with a [base path](#a-whole-site-under-a-path-base_path) it adds that. Use it wherever the script makes a URL of the site itself (`fetch`, `location.href`, `new WebSocket`), and the script works wherever the site is placed. It takes a path that starts with one `/`, with a query and a fragment if needed (`/search?q=rust`, `/about#team`), and throws a `TypeError` for anything else (`https://…`, `//example.com`, `about`).
  - It works in the script of a component and in the files of `src/modules/`. The build defines `hermet` inside each file that uses it, not on `window`. A comment or a string that names it adds nothing.
  - A file that uses it and has something else called `hermet` stops the build.
- You choose both the element name (`x-buy`) and the file name (`buy.html`). The name passed to `customElements.define` must match the element name in the HTML.
- The JS is included in `{hermet:head}` on every page (one file per Client Island, or a single bundle; see [Serving the JS](#serving-the-js-one-file-per-client-island-default-or-a-single-bundle) below). On pages without the element, it does nothing. A Client Island can instead be loaded only on the pages that have its element ([`for`](#loading-a-client-islands-js-only-on-the-pages-that-use-it-for)), or later: when it is about to be used, comes on screen, or a media query matches ([`load`](#loading-a-client-islands-js-later-load)).
- **A custom element is the recommended form; the build does not enforce it.** The build checks where a `<script>` may be and that it does not build HTML from strings. It does not check that the script defines a custom element. The reason to use one: the browser starts it for every such element, whenever the element enters the page. A script that runs once (`DOMContentLoaded` and `document.querySelector`) reaches only the elements that are there at that moment, so an element added later (for example one that another Client Island makes by cloning a `<template>`) gets no behavior. Server Island fragments are not such a case: they arrive in the same response, so they are in the page before `DOMContentLoaded`. A script with no element of its own (a keyboard shortcut for the whole page) can be written without a custom element.
- **Do not rely on the order in which the scripts run.** They are loaded in the order of the files' paths under `src/` (within `src/components/`, alphabetical by file name), so `island_demo.html`'s script runs before `stage.html`'s whatever the page looks like, and renaming a file changes the order. When one Client Island's script runs, another's element may not be defined yet: it is still a plain element without its methods. Two ways to connect Islands that do not depend on the order:
  - A DOM event, for something that happens after the page has loaded (a click, a response from the server): one Island announces (`document.dispatchEvent(new CustomEvent("cart:changed", { detail }))`), the others listen. Neither needs the other to be defined (see [Combining a Server Island and a Client Island](#combining-a-server-island-and-a-client-island)). An event reaches only the listeners that are registered when it is sent, so it does not carry a starting state: an Island that announces while its script starts is not heard by an Island whose script runs later. For the state at the start, each Island reads it itself when it starts (from the HTML the server rendered, or from the other element once it is defined), and listens for the changes after that.
  - To call a method of another Island's element, wait until it is defined: `customElements.whenDefined("x-stage").then(() => stage.use(…))`.
- A component's file may contain only a `<script>` and no HTML. The element is then rendered elsewhere. This form needs neither a view type nor `hermet::template!`.
- The `<script>` may also sit in a Server Island's own file, after its HTML (`cart.html` in `examples/shop`: the per-user count and the behavior of its `<x-cart>` in one file). The script is still a public asset, loaded like any Client Island's; only the HTML is per-user.

Create elements by cloning a `<template>` rendered by the server, and set values through `textContent` or attributes.

```js
const item = template.content.firstElementChild.cloneNode(true);
item.querySelector("a").textContent = heading.textContent;
item.querySelector("a").setAttribute("href", "#" + heading.id);
list.replaceChildren(item);
```

APIs that build HTML from strings are unavailable. With `require-trusted-types-for 'script'; trusted-types 'none'` in the CSP, supporting browsers throw on assignments to `innerHTML` and similar sinks. The loophole of site JS creating its own policy is closed as well.

Client Islands are primarily for transient, on-screen state. They may also `fetch` your own site's APIs and update the display in place (insert received values through `textContent` or attributes). Whether to submit a form and reload the page (PRG) or call an API without reloading is up to you.

#### Libraries and shared code (`src/modules/`)

A Client Island that needs a library (a chart, an editor, a map), or code that two Client Islands share, loads it from `src/modules/`. Each `.js` file directly in that folder is one ES module. The file's name is the name it is imported by:

```
src/modules/uplot.js       → import("uplot")
```

```js
// src/components/chart.html, inside its <script type="module">
customElements.define("x-chart", class extends HTMLElement {
  async connectedCallback() {
    const { default: uPlot } = await import("uplot");   // fetched here, the first time an <x-chart> is on a page
    new uPlot(options, data, this);
  }
});
```

- **Write `import("name")`, not `import … from "name"`.** Hermet's CSP allows scripts by hash only. A file loaded with `import()` passes it in every browser; a file loaded by a static `import` does not pass it in Safari. So the build refuses a static `import` (and `export … from`) in a module and, on a site that has modules, in a Client Island's `<script>`, and says where it is. `export` of the module's own values is how a module is written. (On a site without `src/modules/`, a static import in a Client Island loads nothing in any browser, as before: the policy has no hash for the file it names. The build does not look for it there.)
- **The build finds a static import by reading the JS, without a JavaScript parser.** It reports one only at the top level of the file, where a statement starts, when the whole declaration is there. Telling a regular expression from a division takes a parser in the end, so it can be wrong: if it reports text inside a regular expression (`/;import "x"/`), write that expression with `new RegExp("…")`.
- **A module is one file with nothing to import statically.** Use the single-file ES module build a library publishes (often named `*.esm.js` or `*.module.js`), as it is. A library published only as many files that import each other does not fit; bundle it into one file first, outside Hermet. A module may load another module with `import("name")`.
- **How it reaches the browser.** The build serves each module as `/assets/<name>.<hash>.js`, like a Client Island's JS, and writes an import map into `{hermet:head}`: the name, the URL, and the file's `integrity`. The policy gets the hash of the import map and of each module, and nothing else: no `'self'`, no host. A module is not a `<script>` of the page: the browser fetches it when a Client Island imports it, once.
- **The policy still applies inside the library.** A library that builds HTML from strings (`innerHTML`) or uses `eval` throws under Trusted Types and the CSP, as a Client Island would. The build does not search a module for these (a library may name them without using them), so open the page once in a browser with the console open. A library's own stylesheet goes in `src/global.css`: it names its classes itself, and classes in `global.css` keep their names.
- Names are lowercase letters, digits, `-` and `_` (`date-format.js`). The folder holds nothing else: no subfolders, no other kinds of file (keep a library's license text elsewhere in the site, for example in `licenses/`). Hidden entries (names starting with `.`, such as `.DS_Store`) are left alone and never served. A module and a Client Island's file cannot have the same name (both would be `/assets/<name>.<hash>.js`).
- A module whose contents are made at build time (a search index made from the pages) is handed over by the render program of static generation instead: `hermet::built_modules` (see "A module made at build time" under [Rendering and serving HTML](#rendering-and-serving-html)).
- A site without `src/modules/` gets no import map, and the same `<head>` and policy as before.

The check site `examples/client-loading` draws a chart with [uPlot](https://github.com/leeoniya/uPlot) this way (`tests/loading.mjs` opens it in Chromium).

Import maps with `integrity` are in Chrome and Edge 127, Safari 18 and Firefox 138. In an older browser the import is refused (the policy has no other way in), so the Client Island that imports does not get its library; the page's HTML is as it was.

#### Loading a Client Island's JS only on the pages that use it (`for`)

By default a Client Island's JS is loaded with every page of the site, and does nothing on a page without its element. Name the element on the `<script>`, and the JS is loaded only on the pages that have it:

```html
<!-- src/components/chart.html -->
<x-chart data-x="{x}" data-y="{y}"></x-chart>
<script type="module" for="x-chart">
customElements.define("x-chart", class extends HTMLElement { /* … */ });
</script>
```

- `for` names the custom element the script defines (several names are separated by spaces: `for="x-chart x-chart-legend"`). A page gets the `<script>` in `{hermet:head}` when its HTML has a start tag of one of them, and not otherwise. The page is read after it is rendered, so it does not matter which template the element came from (the page's own, a component's, the layout's).
- **A Server Island's fragment is read the same way.** The page's `<head>` is sent before its Server Islands have run, so when a fragment has the element, the `<script>` is sent just ahead of the fragment (with `async`: it does not wait for the page's other Islands). A file the page already has is loaded once.
- **An element inside a `<template>` counts**: that is where a Client Island clones elements from, and where a declarative shadow root is. An element that only JS makes (`document.createElement("x-chart")` on a page whose HTML has none) does not count: put a `<template>` with the element in the page, or leave `for` out for that Client Island.
- **A `<script>` without `for` is loaded with every page, as before.** That is also the way for a script that is not for one element (one that listens on the document, for example).
- This works the same on a page rendered on request (the cached page is the one with its own `<head>`) and on a page generated at build time. A generated page is read after the post-processing step (`assemble`), so an element that step puts into the page counts.
- **The policy does not change with the page.** There is still one CSP for the site, allowing every script of the site by hash; a page's `<head>` only leaves out what the page does not use. So nothing is added to `_headers`, and a generated site's rules fold as before. (The pages of a folder of Markdown whose `layout.html` has a `<script>` have a policy of their own, the site's with the hash of that JS: [Pages from a folder of Markdown](#rendering-and-serving-html).)
- An element name is on one `<script>` only. `for` cannot be used with Client Island bundling (`experimental-island-bundle`): the bundle is one file, loaded with every page. The `<script>` of a folder of Markdown's `layout.html` is not part of the bundle, and can have `for`.
- The build does not check that the script defines the element it names: a misspelled `for` gives a script that is on no page.

#### Loading a Client Island's JS later (`load`)

A Client Island that a visitor may never use can wait. Add `load` to a `<script>` that names its element with `for`:

```html
<!-- src/components/menu.html -->
<x-menu> … </x-menu>
<script type="module" for="x-menu" load="hover">
customElements.define("x-menu", class extends HTMLElement { /* … */ });
</script>
```

| `load` | The file is loaded | For |
| --- | --- | --- |
| (not written) | With the page | What the first screen needs |
| `hover` | The first time the pointer comes over the element or the keyboard focus enters it. On a touch screen that is the first touch | A menu, a dialog, an editor: what most visitors never touch |
| `visible` | The first time the element comes within 200 px of the part of the page on screen | A chart, a map or a comment form far down the page |
| `media (max-width: 600px)` | When the page has the element and the media query matches: at once, or later when it starts to match (the window is resized, the device is turned) | A menu that only a narrow screen has; motion only where `(prefers-reduced-motion: no-preference)`. A device the query never matches never fetches the file |

- `for` names the element to watch (as above), and is required with `load`. Each file is loaded once.
- **Until then the element is plain HTML, so make it work without the JS.** With `load="hover"`, the first click or tap can arrive before the file has loaded, and Hermet does not replay it: a replayed click is not a click the user made, so the browser would refuse what needs one (the clipboard, playing audio, opening a window), and a form would have been held back. Use a link or a form that works as it is, to which the JS adds behavior; or leave `load` out for a Client Island whose first tap must be handled by the JS. On a desktop the pointer reaches the element before the click, so the file is usually there in time; on a touch screen the first tap is the first signal.
- **`visible` is about the element's own box.** An element that is not rendered (`hidden`, `display: none`) or has no box of its own (`display: contents`) is never near the screen, so its file is not loaded until it is shown. The 200 px are fixed.
- **`media` takes a media query as CSS writes it**, after the word `media` and a space: `load="media (max-width: 600px)"`, `load="media (400px <= width <= 700px)"`, `load="media print"`. The build checks that there is a query, its characters and its brackets (`html.client_load`). It does not check that browsers know the query: one they do not know never matches, and the file is never loaded. An element that has been removed from the page when the query starts to match does not count. Once loaded, the JS stays when the query stops matching; what the element does then is the JS's own business (`matchMedia`).
- The element may arrive later (in a Server Island's fragment, or added by a script) or be inside another element's shadow root. For `hover` the loader listens on the window (an open shadow root). For `visible` and `media` it reads what is added to the document and to the open shadow roots in it, and stops when there is nothing left to load.
- **A shadow root attached later is not found (`visible`, `media`).** When a script attaches a shadow root to an element that is already in the page, after the page has been parsed, the loader is not told, so it does not see the elements put in that root: their `load="visible"` or `load="media …"` file is never loaded, and nothing reports it. The same holds for a closed shadow root. Write a Client Island that is used there without `load`, so its JS is loaded with the page as usual. (A declarative shadow root, a shadow root attached while the page is parsed, and one attached before its element is put in the page are found.)
- **How it reaches the browser.** The file is served like any Client Island's JS, but it is not a `<script>` of the page. `{hermet:head}` gets a small inline loader (allowed by its hash) and the import map gets the file's `integrity`, so the loader's `import()` passes the policy as a Client Island's does. A site without `load` gets no loader, and the loader has only the parts the site's `load` values need. This path (an `import()` from an inline script that is not a module) is run in Chromium by `tests/loading.mjs`, and was run once in Safari 27.2 on macOS 15 and macOS 26 ([the record](docs/verification.md#the-loader-of-load-in-safari)). In Firefox, what has been run is the `import()` of a module script (Issue #53), not this loader.
- A page that has no `load` element, no Server Island, and no `<script type="module">` drops the inline loader (and drops the import map too when the site has no modules in `src/modules/` or `built_modules`). Pages that keep the loader share the same inline script (naming every `load` element of the site and its file, so the CSP stays the same on every page); only the file of an element that the page has, and that is hovered, near the screen or matched, is fetched.
- `load` cannot be used with Client Island bundling (`experimental-island-bundle`): the bundle is one file, loaded with the page. The `<script>` of a folder of Markdown's `layout.html` is not part of the bundle, and can have `load`.
- A Client Island can also load code at a moment of its own choosing: `await import("name")` of a file in [`src/modules/`](#libraries-and-shared-code-srcmodules) works anywhere in its JS (in a click handler, after a timer).

#### Serving the JS: one file per Client Island (default) or a single bundle

By default each Client Island is served as its own file (`/assets/<name>.<hash>.js`), and `{hermet:head}` contains one `<script type="module">` per Client Island. The files are served with a one-year `immutable` cache lifetime and `nosniff`, so a browser that has fetched one does not fetch it again until its content changes.

The build writes the JS files to `.hermet/public/assets/`, and Cloudflare Static Assets serves them ahead of the Gate (the Gate never returns JS). This is the same mechanism as static files (`assets/`): Hermet adds `.hermet/public` to the configuration it deploys. Put `.hermet/` in `.gitignore` (`hermet new` does).

Requests for JS do not run the Worker, so they use no Gate CPU time (the measurements are in [docs/verification.md](docs/verification.md)).

Using Static Assets adds an upload step when deploying to Cloudflare. In some environments only this step of `wrangler deploy` fails (for example, behind a proxy that rewrites the Authorization header in transit). The samples are deployed from GitHub Actions, triggered manually (`docs/ci-examples/deploy-shop.yml`, `deploy-law.yml`, `deploy-guide.yml`; the build job's artifacts are uploaded with `hermet deploy --no-build`).

There is an **experimental feature** that bundles the site's Client Island JS into a single file (`/assets/islands.<hash>.js`): the hermet-build feature `experimental-island-bundle`. It is currently used in production by the shop sample. Whether it becomes officially supported will be decided when another site shows a concrete need, so keeping up with future JavaScript syntax and dependency updates is not promised. On a view that fetches the JS for the first time, the browser downloads one file instead of one per Client Island. In a comparison on a site with five Client Islands (2026-11-21), a fresh browser fetched 1 JS file instead of 5, and the JS transfer size went from 7,647 B to 3,425 B. There was no consistent difference in first contentful paint (FCP) or in the time until the Client Islands became usable. The JS of a `<script>` in the `layout.html` of a folder of Markdown is not part of the bundle: it is the JS of that folder's pages alone, served as a file of its own ([Pages from a folder of Markdown](#rendering-and-serving-html)).

To enable it, add a feature to the site's `Cargo.toml` and pass it in the build in `cloudflare.rs` (`worker-build` forwards it to `cargo build`).

```toml
# Cargo.toml
[features]
island-bundle = ["hermet-build/experimental-island-bundle"]
```

```rust
// cloudflare.rs
Config::new().build(Build::worker_build().release().features(["island-bundle"]))
```

In the bundle, each Client Island is wrapped in an async function. Each one has its own variable scope, and while one is suspended in an `await`, the following ones can start initializing. A runtime exception stops only that Client Island and surfaces as an `error` event. Execution order, however, is not guaranteed to match separate files. For example, a task that an earlier Client Island schedules with `queueMicrotask()` runs before the next Client Island when they are separate files, but in the bundle the next Client Island's synchronous initialization runs first. A single syntax error would stop every Client Island, so the build checks both the original Client Islands and the bundle as ES modules (including early errors such as `let a; let a;`). The build also rejects constructs whose meaning would change when wrapped:

- `import` and `export` declarations (a static `import` is refused with separate files too; `import("name")` of a module in `src/modules/` works in the bundle as well)
- `import.meta` (its value would change from the Client Island's file URL to the bundle's URL)
- A leading `#!` line

Enabling the feature adds a JavaScript parser (oxc) to the build, which makes the first build from a clean state about 20 seconds longer (it runs only at build time and is not part of the site's Wasm). Line numbers in browser errors refer to positions in the bundle; the `// island: <name>` line before each Client Island tells you which one it is.

### Combining a Server Island and a Client Island

The Server Island renders the element, and a `<script>` defines the behavior of that same element. Both can be in the Server Island's own file (the HTML first, then one `<script>`), or the script can be in another component's file. The initial data is the server-rendered HTML itself (`data-*` attributes and text content).

"Add to cart" in the shop submits without reloading the page and updates the counts in the cart and the header in place.

```html
<!-- components/cart.html: the per-user count (rendered in the Gate), then the behavior of x-cart (a public asset).
     header.html renders the same x-cart -->
<x-cart>
  <p data-cart-count="{count}">In your cart: <span data-count-text>{count}</span> items</p>
</x-cart>
<script type="module">
customElements.define("x-cart", class extends HTMLElement {
  connectedCallback() {
    if (this.dataset.ready) return; // register once: see the note below
    this.dataset.ready = "1";
    document.addEventListener("cart:changed", (event) => {
      for (const el of this.querySelectorAll("[data-count-text]")) el.textContent = String(event.detail.count);
    });
  }
});
</script>
```

A Server Island's HTML arrives after the page and is then moved to its place in the page. When an element is moved, the browser may call its `connectedCallback` again, so register event listeners only once (the `data-ready` guard above). This comes from moving the fragment, not from where the `<script>` is written.

```html
<!-- components/buy.html: "Add to cart" (a Client Island inside the shared HTML) -->
<x-buy>
  <form method="post" action="/cart/add">…</form>
  <p class="sr-only" role="status" aria-live="polite" aria-atomic="true" data-cart-status></p>
</x-buy>
<script type="module">
customElements.define("x-buy", class extends HTMLElement {
  connectedCallback() {
    const form = this.querySelector("form");
    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      const data = new FormData(form);
      const res = await fetch(hermet.siteUrl("/api/cart"), { method: "POST", headers: { "content-type": "application/json" },
        body: JSON.stringify({ product_id: data.get("product_id"), qty: Number(data.get("qty") || 1) }) }).catch(() => null);
      if (!res || !res.ok) { form.submit(); return; } // guests and the like fall back to the form (and go to the login page)
      const { count } = await res.json();
      document.dispatchEvent(new CustomEvent("cart:changed", { detail: { count } }));
    });
  }
});
</script>
```

- The `<form>` is kept, so without JS this works as PRG.
- Changing a value from JS does not update other Islands that show the same value. Each Island that should stay in sync listens for the event.
- Data that few visitors open (a list of notes, for example) would be read on every view if it were a Server Island, even for visitors who never open it. For such data, a Client Island can call a POST API when the panel is opened and insert the returned values, through `textContent`, into a clone of a server-rendered `<template>` (the same pattern as `x-buy` above). For read-only access, use an uncached GET API (`Api::get`; see [Forms, APIs, and cache purge](#forms-apis-and-cache-purge)).

### Members-only pages

```rust
pub const REGULAR: Member = Member::new("regular");
pub const VIP: Member = Member::new("vip");
```

Hermet provides the session machinery: unguessable IDs, an HttpOnly cookie with the `__Host-` prefix, storage and expiry in KV, a new ID on every login, and deletion on logout. Your site decides, at login, which member type a session has.

**Hermet checks the session cookie before reading KV.** It skips the lookup if the cookie is missing, has an invalid MAC (message authentication code) or has expired. Otherwise, it reads the session, the logout marker and the user's revocation marker in one KV request. Each of the three keys counts toward the read quota, even if it does not exist.

- On the Workers free plan, once KV reads exceed the daily limit they fail until the reset (00:00 UTC each day). During that time, session checks fail even for correctly logged-in users, and members-only pages and the like become unavailable.
- On a paid plan, reads beyond the included amount are billed.
- Limits and prices can change, so check [Workers KV pricing](https://developers.cloudflare.com/kv/platform/pricing/). If this is a concern, Cloudflare WAF rate limiting can throttle requests from the same source.

```rust
// Login handler. The third argument is the session's first values: &[("list", "in-stock")]
let cookie = ctx.sessions().start(User { id }, VIP, &[]).await?;
Ok(Redirect::to(next).set_cookie(cookie))

// Logout
let cookie = ctx.sessions().end().await?;
```

`{:?}` of a `Cookie` prints its name and its `Max-Age`, and not its value: the session cookie's value holds the session's ID, and a debug line in a log does not get it.

**A login that fails leaves the visitor as they were.** `start` checks the session's values first, then stores the new session, and ends the session of the request's cookie last. Values that are refused (a key that is empty, longer than 64 characters or has a character other than ASCII letters, digits and `- _ : .`, or keys and values of more than 2 KB in total) answer 400 with nothing written. When a write to KV fails, the answer is an error and the earlier session is still accepted: if the new session is stored and the earlier one cannot be ended, the new session is deleted again, and its ID was given to nobody. No cookie is set in either case, and the login can be sent again. (Up to 0.11.0 the earlier session was ended first, so a login that failed left the visitor logged out.) Ending the earlier session writes two markers, as at logout. If only the first is stored, login fails and the earlier session is still accepted. On a site with WebSocket routes, its rooms close its connections (see "When a logout fails" below).

A session's first values go in `start`, not in a `sessions().set(…)` after it in the same request. `start` has just written the session, and KV takes one write a second to a key: the second write would be refused in production (429) with the session already stored, while the local KV of `hermet dev` would let it pass. So `set` after `start` is refused everywhere: the handler answers 500, and the log says to give the values to `start`. In a later request `set` works as usual.

`Member` is a snapshot taken at login. When a user's member type changes or their contract ends, revoke all of that user's sessions. (This stores a revocation marker for the user meaning "sessions older than this time are invalid." It adds one KV read to every request from a logged-in user that reads the session: a public page without Server Islands, and a `HEAD` of a public page, read no session.)

```rust
ctx.sessions().revoke_user(&User { id }).await?;
```

**How far you can rely on `revoke_user` succeeding**: with KV, older sessions may still be accepted after `revoke_user` succeeds, until the change propagates to every location. If `Reject::TooManyRequests` is returned, that call failed. For use cases that need immediate, guaranteed forced logout, the KV-based `revoke_user` alone is not sufficient.

**Revocations that overlap, and the record that orders them.** KV has no write that depends on the value stored: of two writes to a key it keeps the one it received last. So where each `revoke_user` writes the user's revocation time itself, two revocations of one user that overlap can leave the older time, and a session issued between the two stays valid. That applies equally when it is called from several paths, such as an admin action and a webhook. Where the Worker has **the record of the user's revocations**, this cannot happen. The record is a Durable Object of Hermet's, one object per user. `revoke_user` goes through it: it keeps the user's latest revocation time, which does not go back, and it alone writes the time to KV, one write at a time (a write begins after the one before it has ended, and carries the latest time the record has at that moment).

A site with [WebSocket routes](#websocket-routes-rooms) has the record already, in every mode with `WebSockets::Enabled` or `WebSockets::DisabledKeepData`: it is the record of the user's connections. A site without them turns it on, per mode:

```rust
// cloudflare.rs
Worker::new("my-site").revocation_record(RevocationRecord::Enabled)
```

```rust
// src/lib.rs, beside the Gate and the Shared Renderer. The line of a site with WebSocket routes: in a mode without them it
// writes the record's class alone
hermet::websocket_classes!(manifest::app());
```

- **`Ok` says that KV holds a time at or after this call's.** The revocation time of a user never goes back, whatever order the calls and their writes arrive in.
- **An error says that this is not known, and the call is made again.** 429 (`Reject::TooManyRequests`) when KV refused the write for its rate: KV takes one write a second to a key, so a second revocation of the same user within a second can be refused. 500 when the write failed, or when the record did not answer in three tries. A revocation the record received is not lost with the error: the record writes the latest time again by itself (2 seconds after the last call whose write failed; when that write fails too, after twice as long each time, up to once an hour), so a call that answered an error can still take effect.
- **This changes one answer on a site with WebSocket routes.** Up to 0.11.0, `revoke_user` there wrote the time itself when the record did not answer, and answered `Ok`. Now the record alone writes, and a record that does not answer is an error: a write beside the record would be outside its order.
- **Operation history** keeps up to 256 caller-supplied IDs per user for 24 hours across revocations and room disconnects. At capacity the record accepts retries and refuses new explicit IDs until space is available. Ordinary `revoke_user` still advances the marker and schedules room notifications without using a history slot. Keep `SessionDisconnect` values in trusted server storage.
- **`revoke_user_with_disconnect` called again under the same operation ID keeps the time of its first call**: the record keeps the operation for 24 hours, so a session the member has started since stays valid. On a Worker without the record nothing keeps the operation. The call there reads the user's marker and leaves one from the time in the ID on (an operation ID is a UUIDv7, and carries the time it was made); otherwise it writes the time of the call. A call again therefore changes nothing where KV shows the first call's marker, and where KV does not show it yet (another location, within about a minute) it writes its own time, which also ends a session started since. The marker that is left can also be another revocation's, made after the ID: make the ID when the revocation is decided. An ID is refused past its 24 hours, as the record refuses it. An ID ahead of the Worker's clock is refused here whatever the distance (`OperationRefused::Ahead`; the record, which keeps the operation, takes one up to 60 seconds ahead): the first call would write a marker from before the ID's time, and the call again would not leave it. An ID from `OperationId::generate()` in the Worker is not ahead. One made on a machine whose clock is ahead is refused until that moment has come, and the call is made again then.
- **What the record does not change**: a request reads the marker from KV, not from the record. A session from before a revocation can still be accepted at a location until KV shows the marker there (the first paragraph).
- **What the order rests on**: Cloudflare documents that KV keeps the last write to a key, and recommends writing a key from one place, such as a Durable Object, where the order matters. The record never has two writes under way at once. The documentation does not spell out the case of two writes from one place, one begun after the other was answered; Hermet reads "the last write" as covering it.
- **During a deploy** two versions run side by side, in the Gate and in the records: Cloudflare releases new code location by location, and by its default (the `deferred` code update strategy) a Durable Object that is active keeps the code it runs until it goes idle, for up to 300 seconds. So a user's record can run the earlier version while the Gate runs the later one, and the other way round. A Gate of 0.11.0 or earlier asks the record and then writes the marker itself, outside the record's order, and so does a Gate of this version that is answered by a record of 0.11.0 or earlier: the order holds for a user from the moment the Gates and that user's record run a version with the record's write. Meanwhile the record writes the latest time once more, 5 seconds after the last revocation from such a Gate, which puts the latest time back if that Gate's write arrived after a later one. This write is kept apart from the record's own writes and their retries: a write of the record's that succeeds within those 5 seconds does not cancel it. It is one write. A write of such a Gate that reaches KV later than that is not put right until the user's next revocation. A record of 0.11.0 or earlier keeps the latest time too, but when it starts running this version it does not write that time again, so a time that a Gate of this version put out of order while the record ran the older version stays as well. Such a time can be put out of order only in the minutes in which the versions run side by side (up to 300 seconds for a record in use), but it stays until the user's next revocation, or until the sessions it should have ended expire.
- **What it costs**: a Durable Object is billed by its requests, its running time and the rows it stores. A revocation is one request to the user's record, with a few rows written, and the record keeps one small row per revoked user for as long as KV keeps the marker (400 days). With the record alone, a logout or a login that replaces a stored session also makes one request to the user's record and writes a row when it first records the end. A login with no previous session makes no such call. A site with neither class makes no record calls.
- **Taking it out**: `.revocation_record(RevocationRecord::DeleteData)` deletes every user's record at the next deploy, **and that cannot be undone**. KV keeps its markers, so the sessions that were revoked stay revoked; what goes is the order of the revocations to come, and the operations of the last 24 hours. A deploy stops when the class exists at Cloudflare and the mode has no setting for it, and says what to write. In a mode whose WebSocket routes keep their classes the line is refused (the routes run on the record); with `WebSockets::DeleteData` the record goes with the rooms, unless the mode also says `RevocationRecord::Enabled`, which keeps it. A record kept that way drops what it held of the rooms (the rooms each session was in, and the notices it still owed them), because the rooms' objects and the connections they held went with their class. `revoke_user_with_disconnect` answers `Complete` there, also under the ID of a revocation that was `Pending` before the deploy. The record goes by the Worker's code having no class for the rooms, which Cloudflare takes only when the class is deleted or was never there. A binding to the rooms that is merely missing confirms nothing, and stays an error.
- **Adding WebSocket routes to a site that has the record alone**: after that deploy a user's record can still run the version without the rooms for a while ("During a deploy" above; it concerns a user whose record was active at the deploy, one revoked in the seconds before it). That version has no room to tell when a session ends, so it takes no registration of a connection: the member's WebSocket handshake answers 503 until the record runs the new version, and the browser connects again. No connection opens that a revocation could then miss.
- **On `hermet dev`** the record runs in the local Worker, and its data is kept with the other local storage. The local KV has no limit on writes to a key, so the 429 is seen on Cloudflare only.

A login link can be built in a Server Island with `ctx.login_url()`. It points to the login page with the current page's path and query in `?next=`, the same form as the redirect a guest gets on an `only_for` page (for `/products?sort=price`, it is `/login?next=/products%3Fsort%3Dprice`). It has a value only inside a page's Server Island (it is `None` when there is no `App::guest_redirect`, and on the login page itself; what forms and APIs receive does not have this method). On the page a form shows again for input it did not accept (422), the link comes back to where the visitor is: the form's own address when a page answers there, or else the page the form was sent from (the Referer, when it is this site's). There is none when that is the login page, or when neither says where the visitor is (a form at a path with no page, sent with no Referer or from the page shown for an earlier refusal). The login page is the page at the path given to `App::guest_redirect`, whichever way it is written there: `App::guest_redirect("/login/")` is the page at `/login`, and the links and redirects go to `/login`. Because it comes from a Server Island, displaying it requires JS. The login handler must always validate the received `next` with `LocalUrl::new`.

```rust
let login = ctx.login_url().cloned().unwrap_or_else(|| Url::local("/login").unwrap());
```

A KV delete usually reaches the whole network in about 60 seconds, but there is no guaranteed upper bound. Until then, a deleted session may still be accepted in other data centers.

A stored session records the version of the protection scheme. When a Hermet upgrade changes how sessions are protected, sessions from the previous version stop being accepted and users log in again once. The cookie's MAC is such a change: after the first deploy that moves a site from Hermet 0.11.0 or earlier, every member logs in once. While the two versions run side by side (seconds, as a rule), each treats a cookie the other issued as a guest's.

The session TTL (`ttl_days`) is at most 400 days. Hermet keeps revocation markers and logout markers for stored sessions for 400 days. For email login the session clock starts when the code is requested. Let outstanding codes expire before changing the code lifetime.

**When a logout fails**

Logout writes a room marker and a session marker before deleting a stored session. Both writes are required even when this deployment has no WebSocket routes. This costs one extra KV write on those sites and lets rooms on another deployment learn about the logout at their next check. A marker also covers a concurrent settings save. KV propagation still takes time.

When KV does not show a session yet, Hermet tells the connection record first if available. A full record can return 429. For a verified cookie with an expiry, Hermet then stores both markers for the remaining lifetime (at least 60 seconds). Once both markers are written, a failed deletion is logged and logout can succeed. Legacy cookies without an expiry still require successful deletion.

If this Worker has not received a newer session key, logout returns 503 and keeps the cookie so the visitor can retry. A missing binding for the connection record leaves the room marker as the fallback during a deployment change.

- **What a logout costs the record**, on a site with the two classes. The numbers are counted by `examples/websocket-checks/tests/cost.mjs`, which CI runs; a write of the record is one row written, and so is a write of its alarm.
  - **A cookie the site did not issue** (a made-up ID, tag or MAC, or the cookie of a version before the MAC): nothing. The Gate reads no key of KV for it and deletes none, and no record is called; for a made-up tag none is made. Before the MAC, each such logout cost three KV reads, one KV delete, one request to a record and two rows written, and left about 110 bytes for 400 days (about 210 bytes in a record of its own for a made-up tag).
  - **A session KV shows:** one request to the user's record and one row written. With connections to close, the record is written twice (before the rooms are told, and with their answers), each time with its alarm: four rows. Sent again, the logout writes nothing in KV (the Gate finds the logout marker) and asks the record for the state of the closing: one request, and no row written once the record has the end.
  - **A session KV does not show:** one request and one row written, and about 110 bytes kept until the session's expiry the cookie carries (400 days for a cookie of the form before the expiry). The same cookie sent again costs one request each time and writes nothing: the record finds the end it already keeps and leaves what is stored as it is. The first logout also writes two KV markers for a cookie with a verified expiry and attempts one KV delete.
  - **A cookie whose session has expired:** nothing. The Gate refuses it by the expiry it carries, before anything is read: no KV read, write or delete, and no record is called. In the run CI counts, ten logouts with the cookies of two expired sessions (one KV still showed, one it did not) did nothing; before the expiry was in the cookie, the same ten cost 30 KV reads, two KV writes of markers kept for 400 days, six KV deletes, and six requests to the record with two rows written.
  - **What bounds it.** The cap of 64 bounds what one user's record keeps (about 7 KB), and only a user who has logged in has a record of this kind, so the stored total is bounded by the number of users who logged in, not by the number of requests. A limit on the site's logout API (`Api::post(…).limit(…)`) bounds how many requests one sender can cause. What remains for anyone to send without a cookie of the site's costs no storage operation.
  - **Rooms a session left.** When a session's last connection in a room closes, the room makes one request to the user's record, and the record writes one row (the room taken out of the list). In return the logout tells only the rooms the session is in now. In the run CI counts, three sessions are in two rooms each and visited 0, 10 and 50 other rooms before: each of their logouts told two rooms, and the record was about 360 bytes after each logout. A record that kept every room told 2, 12 and 52 rooms, and grew with the name of each room.
  - **The alarm** is written when a record is made and when work of its own starts or ends (a notice to a room that has to be tried again), not by every call, and the record itself is not written by a call that changes nothing in it: a user's first handshake is two requests to the record and three rows written, and each later one two requests and two rows. In the run CI counts (nine handshakes of one user in four rooms, then the logouts above), the record writes 25 rows where it wrote 54 while every save wrote the record and set the alarm.

What does not fail a logout: a deletion that fails after the markers of a session KV showed are stored (above), and a record that does not answer while the marker for the rooms is stored.

**Telling the visitor that a logout failed.** `end` and `end_with_disconnect` answer `Err` then (on a site without WebSocket routes as well). What `Err` says for certain: the logout was not completed, or could not be confirmed as complete; Hermet has deleted no cookie; and the same logout can be sent again. It does not say whether the session is still accepted. Often it is: nothing was changed, or only the marker for the rooms was stored. It can also be a session that is not accepted where the request arrived, with its cookie kept: the session KV does not show it there, which is the case of the 429 above and of a key that could not be deleted. On a site with WebSocket routes its connections may be closed already, whether or not it is still accepted. So the page does not say "you are still logged in". Passed on with `?`, the error is answered as a bare status (429, 500 or 503, one line of plain text), which tells a visitor nothing of what to do. A form that says it handles the error itself:

```rust
pub async fn logout(ctx: context::Form, _form: FormData) -> Result<Redirect, Reject> {
    match ctx.sessions().end().await {
        // The session has ended: the answer deletes the cookie
        Ok(cookie) => Ok(Redirect::to(LocalUrl::new("/").ok_or(Reject::BadRequest)?).set_cookie(cookie)),
        // The logout is not confirmed as complete: no cookie is deleted, and the page says to try again
        Err(reject) => {
            worker::console_error!("logout: {reject:?}");
            Ok(Redirect::to(LocalUrl::new("/logout-failed").ok_or(Reject::BadRequest)?))
        }
    }
}
```

- `/logout-failed` is a page of the site. It says what is certain, and no more ("Logging out could not be confirmed as complete. Wait a little, then try again."), and it has the logout button again. Trying again a little later is what helps in each case: a write KV refused is accepted again, and a logout answered 429 because the record keeps no more ends succeeds once KV shows the session at that location (about 60 seconds as a rule; there is no guaranteed upper bound).
- Do not delete the cookie yourself in that branch. The session may still be accepted from a copy of the cookie, and its WebSocket connections may still be open, while the visitor believes they have logged out.
- The handler logs the error: Hermet logs the reason of a 500 when it answers with it, and this one is handled.
- An `Api::post` that a page's script calls can pass the error on with `?`. The script reads an answer that is not 200 as a logout that was not confirmed, and shows the same message. Such a status says nothing about whether the session is still accepted, and other refusals come with one too (a limit's 429, the Origin check's 403).

#### The session cookie and the session keys

The cookie value is "user tag.session ID.key number.expiry.MAC". The user tag is the leading part of the SHA-256 of the user ID; the user ID itself is never in the cookie. The expiry is the session's (Unix seconds), the same time as the cookie's `Max-Age` and the stored session's expiry; a session is not extended, so it does not change. The MAC (message authentication code) is the first 16 bytes of an HMAC-SHA256 over the tag, the ID, the key number and the expiry, made with one of the Worker's session keys: an expiry cannot be changed without the MAC failing.

The Gate checks the MAC before it reads anything. A value the site did not issue (a made-up ID or tag, a changed MAC, a key number the Worker has no key for, the cookie of a version before the MAC) is a guest's: no key of KV is read, written or deleted for it, and it reaches no record of a user's WebSocket connections. That holds for a page, a logout and a WebSocket handshake. A cookie the site issued whose expiry has come is refused the same way: its session cannot be used, so nothing is read or told for it, and a logout with it answers at once and deletes the cookie. For a value the site issued that has not expired, the Gate then reads the session, the logout marker, and the user's revocation marker in parallel, in one step. The MAC replaces none of those reads: a session that was logged out or revoked, or that expired earlier because `ttl_days` was shortened, is refused as before.

The cookies issued before the expiry was added ("user tag.session ID.key number.MAC") are still accepted, with a MAC of their own. For these four-part cookies, the Gate reads the session store as before, and an end the record keeps for them stays 400 days. They are not issued any more, and the last of them expire with their own `Max-Age`. No release issued that form: only a site built from `main` between the two changes has such cookies, and its members stay logged in. A site that moves from 0.11.0 or earlier has none of them, and every member logs in once (above).

This holds one way only. A Gate of a version before the expiry reads four parts and refuses a fifth, so **after a rollback to such a version, the members who logged in after the upgrade are guests** and log in again; the members whose cookies are older stay logged in. After a rollback to 0.11.0 or earlier, every member who logged in on this version is a guest and logs in again: that version accepts neither the cookie nor the stored session.

A session key is a secret of the Worker named `HERMET_SESSION_KEY_<number>` (1 to 9999): 32 bytes from the operating system's random source, written as 43 characters of base64url. Each mode's Worker has its own.

- **`hermet deploy` makes the first key when the site uses `App::sessions`.** For these sites, it reads the names of the Worker's secrets before uploading. If the Worker has no key, the upload that enables sessions also sets key 1, even when earlier versions of the site had no sessions. The value is made on the machine that deploys, sent in that one request, and written nowhere else: not to a file, the terminal or a log. A Worker that has a session key keeps it: no deploy changes, replaces or removes one. When the names cannot be read, the deploy stops before it writes anything.
- **Without `App::sessions`**, deploy skips the session key check and creates no key. The final report still tries to list secrets. A Worker that already has one keeps it for rollbacks. `hermet deploy --no-build` uses the manifest result saved in the build record. Older Workers and build records that do not report session use still get a first key. Update both the CLI and the site's Hermet dependency and rebuild to use the new behavior.
- **A Worker with sessions but without a key** accepts no session cookie, and a login answers 500: the log line names the secret that is missing.
- **Adding a key keeps existing sessions active.** `hermet session-key add` makes the key of the next number and sets it on the Worker. This can also set key 1 explicitly, even on a site without sessions. From then on the Worker signs new cookies with its highest-numbered key and still accepts the cookies of the others, so nobody is logged out. `hermet session-key remove <number>` takes one of the other keys away: the new Worker version stops accepting cookies signed with that key, and those visitors log in again. The key new cookies are signed with cannot be removed; add the next one first. Both take effect without a deploy (Cloudflare starts a new version of the Worker with the secret changed), and neither prints a value.
  - A routine change: `add`, wait as long as a session lasts (`ttl_days`), then `remove` the old number. No session is cut short.
  - A key that may be known to someone else: `add`, then `remove` the old number at once. Everyone who logged in under the old key logs in again.
  - While Cloudflare takes a change to every location (seconds, as a rule), a location that has not seen `add` yet treats a cookie of the new key as a guest's.
- **Check version preview URLs when rotating keys.** A key change leaves earlier Worker versions intact. Their preview URLs can still serve those versions with their earlier keys and access to the same storage. Keep previews enabled only if every reachable version may still use those keys and bindings.
  - Before rotating, check the Worker's preview URL setting in the Cloudflare dashboard. To turn previews off, set `.preview_urls(false)` on the Worker in `cloudflare.rs`, run `hermet deploy` for the same mode and check for `preview URLs: disabled`. This leaves the regular `workers.dev` setting unchanged.
  - After removing a key, check that no earlier version with that key still serves traffic through a deployment or a preview URL. Check again before rolling back or enabling previews. The `session-key` commands leave the preview URL setting alone.
- **One at a time for a Worker.** `hermet deploy` and `hermet session-key add` choose the name of a new key from the list of secrets they read, and Cloudflare's API has no write that fails when the name is taken. Two runs for the same Worker that read the list before either writes choose the same number, and the second value replaces the first: the cookies signed with the first are no longer accepted, and those visitors log in again. Run the deploys and the key changes of a Worker one at a time, across CI and your own machine. In GitHub Actions, a concurrency group named after the Worker does this for the jobs of a repository:

  ```yaml
  jobs:
    deploy:
      runs-on: ubuntu-latest
      # One deploy or key change of this Worker at a time; a later one waits, and none is cancelled
      concurrency:
        group: hermet-my-site-production
        cancel-in-progress: false
  ```
- **What a key protects.** Someone who has a key can make cookies whose MAC is right, and so make the Gate read KV and call a record for them, as anyone could before the MAC. They cannot log in with it: a cookie is accepted only with a session stored under its ID, and an ID is 128 random bits. The cookie itself is still what logs a visitor in, so it stays `HttpOnly` and out of the logs.
- **`hermet dev` has a key of its own**, made at the first start and kept in `.hermet/dev/<mode>/state/session-key` (a file only you can read), beside the local KV its sessions are in: `--fresh` empties both. It is never sent anywhere, and the keys of the deployed Workers are never on your machine.
- **The names are Hermet's.** A binding in `cloudflare.rs`, a line of `.dev.vars` and `hermet secret put` are refused a name that starts with `HERMET_SESSION_KEY_`.
- **Where this is checked.** The MAC and the cookies a site did not issue: `examples/websocket-checks/tests/members.mjs` and `tests/cost.mjs`, and `examples/shop/tests/session.mjs`, against `hermet dev`. The expiry in the cookie: `tests/cost.mjs` (the logouts and handshakes of cookies whose sessions have expired), `examples/shop/tests/session.mjs` (a later expiry written into a cookie is a guest's), and the unit tests of `crates/hermet/src/session.rs` (the form of before is still read with its own MAC). What `hermet deploy` and `hermet session-key` send: `session_keys_against_a_mock_api` in `crates/hermet-cli/tests/deploy_mock.rs`. On Cloudflare, with a Worker made for the check (December 2026): the first deploy made key 1; a second deploy left the secrets as they were and the cookie of the first went on; after `add` the old cookie went on and a new login got a cookie of key 2; after `remove 1` the old cookie was a guest's; a Worker left with another secret and no session key answered a login with 500, and the next deploy gave it key 1 and kept the other secret.

For a page with `only_for([...])`, the Gate decides before requesting the page from the Shared Renderer entrypoint. Guests get a 302 to the login page (401 if there is no `.guest_redirect()`), and a user of the wrong member type gets 403.

`.guest_redirect()` accepts only a same-site path (the same check as `LocalUrl`) with no query and no `#` (Hermet appends `?next=` later). Anything else stops the Worker when the manifest is built. `.login()` is the earlier name of `.guest_redirect()`: it still works, and the compiler says it is deprecated.

A page chooses one of two ways to render its shared HTML.

| | `PageBody::new(load)` | `PageBody::per_member(load)` |
|---|---|---|
| What Load receives | `context::Page`: `shared()`, `params()` | `context::MemberPage`: `shared()`, `params()`, `member()` |
| Shared cache | One entry for everyone allowed in | One entry per member type (the Gate puts the type name in `ctx.props`) |
| Use it when | Everyone allowed in sees the same content | Content differs by member type (offers, prices, and so on) |

```rust
// offers.html is a whole document; the page has no Server Island, so the manifest could also take `offers::load` directly
pub fn page() -> MemberPageBody<OffersView> { PageBody::per_member(load) }

pub async fn load(ctx: context::MemberPage) -> Result<Option<OffersView>> {
    let list = match ctx.member() {
        m if m == VIP => Markup::of(&VipOffers),
        _ => Markup::of(&RegularOffers),
    };
    Ok(Some(OffersView { list }))
}
```

- `per_member` can be used only together with `only_for`. Write `Page::at(…).only_for([…]).cache(…)` in that order; without `only_for` you cannot reach `.cache()` (a compile error).
- Only the member type name reaches the Shared Renderer entrypoint, never the `User`. Per-user content goes in Server Islands.

### Logging in with a code sent by email

Hermet has no login by password. A site that wants one checks the password in its own form handler and calls `sessions().start(…)`; it then also owns the choice of hash under a Worker's CPU limit, the limit on guesses and the flow for a forgotten password. What Hermet provides is logging in with a one-time code sent by email, with no password stored:

1. the visitor gives an email address in a form;
2. the site sends a code of six digits to that address;
3. the visitor types the code into a second form, and a session starts.

A code typed into a form, and not a link in the email: a link is opened by mail scanners before the person sees it, and by a mail app's own browser, where the session would start in the wrong place.

```rust
// The manifest. The login flow is a set of routes: the two pages the site gives (GET /login, GET /login/code),
// and the form behind each (POST /login, POST /login/code), which Hermet adds and runs
App::new(hermet::generated!())
    .sessions(Sessions::kv(SESSIONS).members([MEMBER]))
    .guest_redirect("/login")                          // guests are sent here when a page requires login
    .email_login(
        EmailLogin::new(DB, MAIL)                      // the D1 of the requests, the binding that sends
            .secret("LOGIN_KEY")                       // a secret of the Worker
            .from_var("LOGIN_FROM")                    // the variable that holds the sender's address
            // The page with the field `email`, and fn(&str, Option<&LocalUrl>) -> InvalidPage: not an address (422)
            .ask(Page::at("/login", pages::login::load).until_deploy(), pages::login::refused)
            // The page with the field `code`, and fn(CodeRefused) -> InvalidPage: wrong, or gone (422)
            .code(Page::at("/login/code", pages::code::load).until_deploy(), pages::code::refused)
            .message(members::message)                 // fn(&LoginCode) -> LoginMessage: subject and text
            .member(members::of)                       // async fn(Deps, String) -> Result<LoggedIn, Reject>
            .then("/account")                          // where a logged-in visitor goes
            .limit(Limit::brake(BRAKE).per_client()),  // at the entrance of both forms
    )

// The email
pub fn message(code: &LoginCode) -> LoginMessage {
    LoginMessage::new("Your login code", format!("Your code:\n\n{}\n\nIt can be used once, for {} minutes.\n", code.digits(), code.minutes()))
}

// Who an address is, asked once the code sent to it was typed
pub async fn of(deps: Deps, address: String) -> Result<LoggedIn, Reject> {
    let id = /* … the member row of the address; a site anyone may join makes it here … */;
    Ok(LoggedIn::new(User { id }, MEMBER).value("address", &address))
}
```

```sql
-- hermet::LOGIN_TABLES_SQL spans these two migrations in examples/login.
-- db/migrations/DB/0003_hermet_logins.sql
-- The database also needs the table of the exact limit (hermet::LIMITS_TABLE_SQL)
CREATE TABLE hermet_logins (
  id TEXT PRIMARY KEY,
  address TEXT NOT NULL,
  expires INTEGER NOT NULL,
  tries INTEGER NOT NULL,
  next TEXT
);
CREATE TABLE hermet_login_answers (
  login TEXT NOT NULL,
  kind TEXT NOT NULL,
  mac TEXT NOT NULL,
  PRIMARY KEY (login, kind)
);

-- db/migrations/DB/0004_hermet_logins_expires.sql
CREATE INDEX hermet_logins_expires ON hermet_logins (expires);
```

**What the two forms do**

- **`POST` to the first form, with `email`.** What was typed is trimmed and put in lower case. If it does not have the shape of an address, the site's page is shown again (422, the function given to `ask`, with what was typed and the `next` that was sent, when that is a same-site path). Otherwise Hermet stores a login request in D1, sends the code, and sends the browser (303) to the second page, with a cookie that holds the request's ID (`__Host-hermet-login`: HttpOnly, Secure, SameSite=Lax, as long as the code lasts). A field `next` with a same-site path is where the visitor goes after logging in, in place of `then`; anything else in it is not used. A guest sent to the login page from a members-only page has that page in the query (`?next=`): the page's form sends it on in a hidden field, and the page shown again puts back the one it was given (`examples/login`, `src/pages/login.html`).
- **`POST` to the second form, with `code`.** Spaces and hyphens in it are dropped. At the hourly client limit the browser receives 429 with `Retry-After` and only the text `Too Many Requests`. Hermet does not render the site's form or spend a try. Otherwise the right code ends the request; then the site's function (`member`) says who the address is, Hermet starts the session (`sessions().start`) and sends the browser to `next` or `then`. If the values the function gives are ones `start` refuses, the answer is 400: the code is used by then, and a session the visitor came with stands. Otherwise the site's page is shown again (422, the function given to `code`): `CodeRefused::Wrong` when the code is not the one that was sent, `CodeRefused::Gone` when there is no code to answer any more (it expired, it was used, too many wrong codes were typed, or this browser did not ask for one).
- Both are forms like any other: the Gate checks the Origin first, and the limits given with `.limit(…)` are applied before the body is read.

**The two pages**

- `ask` and `code` each take a page and the function for the page shown again. The page answers `GET`, and its form sends `POST` to the page's own path: the path is written once, and `.email_login(…)` adds both routes. The pages are not written again with `.page(…)`.
- Both are needed. An `EmailLogin` without `ask` or without `code` is another type, which `.email_login(…)` does not take (a compile error).
- A page of the flow must be one a guest can open, at one path. A path with `{param}`, or a page with `only_for`, stops when the manifest is built: every request answers 500 with the reason in the log, from the first request in `hermet dev`.
- `.guest_redirect(…)` stays a line of its own. It says where a guest who opens a members-only page is sent, which is the first page here and can be another page (one that offers several ways to log in).

**What holds**

- **A code is used once and expires.** The statement that uses a request removes it: of two right answers at the same moment, one logs in. A code lasts 10 minutes (`.minutes(n)`, from 1 to 60).
- **One request takes 5 answers** (`LOGIN_CODE_TRIES`). A fifth wrong answer removes the code. An input that is not six digits does not count.
- **Optional send limits.** Add `.send_limits(20, 30)` to `EmailLogin` with at least one `.limit(…)` at the forms. This example allows 20 codes per address per UTC day and 30 valid requests for codes per source per clock hour, including requests to an address at its limit. The source is an IPv4 address or an IPv6 /64. Clients with no known address share one count. Size the allowance for shared networks. After ten wrong answers for an address, new sends pause until the next clock hour. Outstanding codes keep their normal expiry, tries and client checks. Someone who knows a member's address can use up its allowance. The member then has to wait for the next clock hour after too many wrong answers, or until 00:00 UTC after the daily limit, to request a new code. Limits use D1 in order, and a later refusal or mail delivery failure does not undo earlier counts.
- **Wrong codes are counted per address and per client** (`LOGIN_WRONG_PER_HOUR`, 10 each clock hour). For an address, a further wrong answer removes the code it was typed for. For a client, Hermet reserves a place before checking the code and gives it back on a correct answer. If all places are taken, the form returns 429 without using a try. `Retry-After` gives the seconds to the next clock hour. A correct answer still in progress can free a place sooner. People sharing a connecting IP share this limit. After waiting, ask for a new code if yours has expired.
- **At most 5 codes are sent to one address in each hour** (`LOGIN_CODES_PER_HOUR`). The next request gets 429 with `Retry-After`, for every address alike. With the 5 answers per code, that bounds the guesses at one address's codes.
- **The answer does not say whether an address is a member.** The first form does the same work for every address: a request, a code, the same answer. The site's function is called only once the code of the address was typed, so "this address is not a member" is said only to someone who reads the address's mail. A site by invitation answers `Err(Reject::Forbidden)` there, or `Err(Reject::Invalid(…))` with a page of its own.
- **The code is not kept as it was sent.** D1 holds an HMAC-SHA256 of the code under the Worker's secret, and the SHA-256 of the ID in the cookie. Six digits are a million values, so a plain hash would be undone at once; with the secret outside the database, the database alone cannot be used to log in. The address of a request is in D1 as text until the request is removed: when its code is used, when wrong codes use it up, and, for a request that expired, when the next code is asked for or at the next scheduled run whose removal succeeds (see "What a site sets up").
- **A debug line does not hold the code.** `{:?}` of a `LoginCode` or of a `LoginMessage` prints neither the digits nor the email's subject and text. `code.digits()` and the message's fields give them to the site's function, as before.
- **`hermet dev` shows the code.** It sends no email and keeps each one as a file (see [`hermet dev`](#development-workflow-with-or-without-wrangler)), so a person or a test reads the code there.

**What a site sets up**

- **The D1 tables**, in the migrations of the database (`db/migrations/<BINDING>/`): the two above (`hermet::LOGIN_TABLES_SQL`) and the table of the exact limit (`hermet::LIMITS_TABLE_SQL`). A missing table answers 500 (503 for the count), with the name of the constant in the log.
- **The secret**, a long random value: `hermet secret put LOGIN_KEY` after the first deploy, and a line of `.dev.vars` locally. Until it is there, or while it is empty, both forms answer 500. Changing it ends the requests that are open. Only Hermet reads it: `bindings().secret(…)` and `var(…)` refuse its name in the site's code (forms, APIs, Server Islands, middleware, the scheduled job), as they do a webhook's signing secret, so a handler cannot give it away.
- **The email binding**, one that may send to any address: `bindings::send_email().allowed_sender_addresses([from])`, without `destination_address`. And the sender's address in a variable.
- **A scheduled run, to remove the requests that expired.** An expired request cannot be answered, and its row (the address, and `next`) stays until something removes it. The first form removes every expired request when a code is asked for; on a site where that is rare, the last addresses that were typed would stay until the next login. `hermet::scheduled` removes them at each run, with or without a job of the site's (`App::cron`): give the site the scheduled entry point and a cron trigger (see [Scheduled jobs](#scheduled-jobs-and-the-purge-queue); `triggers::scheduled("7 * * * *")` is once an hour). An address then stays after its request expired until the next run whose removal succeeds: as a rule the time between two runs, and longer when a removal fails. A removal that fails is written to the Worker's log as an error and stops nothing (the purge queue is still processed); the rows wait for the next run, or the next code. Without a scheduled run nothing else changes: the flow works, and the removal waits for the next code.
- **The expiry index.** Hermet 0.13.0 includes `hermet_logins_expires` in `hermet::LOGIN_TABLES_SQL` so D1 can find expired requests without scanning the whole table. If your database already has the tables but lacks an index on `expires`, put only the `CREATE INDEX` statement above in a new migration. Leave applied files unchanged. Existing logins still work without the index.
- **A brake at the entrance** (`.limit(Limit::brake(BRAKE).per_client())`), so that a flood is cut before D1 and before the sender.
- **Every part of the declaration is needed**: the two pages by the type (above); for the rest, `App::email_login` stops the Worker at startup and names what is missing. So are sessions (`App::sessions`): without them both forms answer 500 with the reason in the log, before a code is counted, sent or used.

**What it costs**

- **Locally, nothing.** `hermet dev` sends none of the emails, so the whole flow can be built and tested with no plan and no sending set up.
- **Deployed, the Workers Paid plan.** A site whose members are the public sends to any address. Cloudflare's Email Sending does that on the Workers Paid plan, and it is in beta. On the free plan a Worker sends only to the account's verified destination addresses, which is not enough for members. The sender's domain is onboarded for Email Sending (see [Sending email](#sending-email)).

**What it does not do**

- Hermet counts each full IP address separately, including IPv6 addresses. People behind one IP share the same allowance. Once they have entered 10 wrong codes between them, everyone on that IP must wait until the next clock hour, even with a correct code.
- Someone who knows a member's address can use up that address's 5 codes of the hour; the member then logs in in the next hour. The brake slows one client down. It does not stop this.
- A new request does not end the earlier ones of the same address: each lasts its 10 minutes.
- The address is compared in lower case, so `Ada@example.com` and `ada@example.com` are one member.

`examples/login` is the whole flow. On a site with languages, the flow takes the visitor's language with `.with_locale::<Lang>()` (see [Serving a site in its languages](#serving-a-site-in-its-languages)).

### Pages, forms and APIs for people let in by Cloudflare Access

[Cloudflare Access](https://developers.cloudflare.com/workers/configuration/cloudflare-access/) puts a login in front of a site: staff log in with the identity provider of their company, and the site keeps no accounts for them. `cloudflare_access` names an Access application on a page, a form or an API. A form's or an API's handler reads who the person is, and so do the page's Server Islands.

```rust
// Cloudflare's: <team>.cloudflareaccess.com, and the application's AUD tag. Neither is a secret
const STAFF: AccessApp = AccessApp::new("bookstore", "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2");

.page(Page::at("/staff", pages::staff::load).cache(Cache::Ttl(60)).cloudflare_access(STAFF))
.api(Api::get(cloudflare_access(STAFF, "/staff/me.json"), api::staff::me))
.api(Api::post(cloudflare_access(STAFF, "/staff/price"), api::staff::set_price))
.form(Form::at(cloudflare_access(STAFF, "/staff/note"), api::staff::add_note))   // context::AccessForm

// A Server Island of the page: runs for each request, and is not cached
pub async fn who(ctx: context::ServerIsland) -> Result<WhoView> {
    let email = ctx.identity().map(|who| who.email().to_string());  // None on a page without cloudflare_access
    Ok(WhoView { email })
}

// POST /staff/price
pub async fn set_price(ctx: context::AccessApiPost, body: ApiBody) -> Result<Json<u32>, Reject> {
    let who = ctx.identity();            // who.subject(): the person's ID in the team. who.email(): the address
    if who.email() != "owner@example.com" {
        return Err(Reject::Forbidden);   // Access says who it is. What the person may do is the site's to say
    }
    …
}
```

- **Three reasons to let a request in, and the handler reads the one that applies:**

  | Written on the path | The reason | The handler reads |
  |---|---|---|
  | `logged_in("/api/cart")` | A session of the site | `ctx.session()` |
  | `only_for([EDITOR], "/api/approve")` | The member type in that session | `ctx.session()` |
  | `cloudflare_access(STAFF, "/staff/price")` | The Access application `STAFF` | `ctx.identity()` |

  `cloudflare_access(…)` goes on the path of a form as well, and its handler takes `context::AccessForm`: what `context::Form` has, with `identity()` in place of `session()`. (The other two are for APIs: a form has its member types after it, `.only_for([…])`.) On a site with languages, `cloudflare_access(STAFF, routes.form("/staff/note"))` gives `context::AccessForm<Lang>`.

  A person of Access is not a `Member` of the site and has no session: the same email address in both is no link between them. `ctx.session()` does not compile in a handler at `cloudflare_access(…)`, and neither does `ctx.identity()` in one at the other two.
- **A page has it after its path**, as `.only_for([…])` is, since the page's `load` does not change: its HTML is one for everyone let in, is cached in the Shared Renderer, and `load` is not told who asks. What is about the person comes from a Server Island of the page, or from an API at `cloudflare_access(…)`. A page or a form with `.only_for([…])` as well asks for both. Browsers get the page as `private, no-store`, and it has no canonical URL.
- **In a Server Island, `ctx.identity()` is an `Option`**, since the same Island can be on a page without `cloudflare_access`. It is `None` there, whoever asks. On the page a form shows again for input that was not accepted (`Reject::Invalid`), it is the person who sent the form.
- **`cloudflare_access` does not make the application or send anyone to a login.** Make the application in Cloudflare (in the Worker's **Access** tab, or in Zero Trust for a host name and a path) so that it covers these URLs. Access then shows its login before the request reaches the Worker. A request that reaches the Worker without a token of that application gets 403.
- **Every request is checked**, whichever way it came in. The Gate verifies the token that Access adds (`Cf-Access-Jwt-Assertion`): the signature (RS256, with the team's keys), the issuer, the AUD tag and the times. A header with an email address in it is not read. So a `workers.dev` address or a preview URL that Access does not guard answers 403.
- **The team's keys** are read from `https://<team>.cloudflareaccess.com/cdn-cgi/access/certs` and kept for ten minutes. A new key is looked up when a token names it and the team is due for a refresh, and a key the team has taken away is refused after ten minutes at the latest. When the keys cannot be read, the answer is 503: no one is let in with an old list. Each Worker isolate starts at most one refresh per team in 30 seconds, including failed attempts. If the initiating client disconnects, the Worker continues the refresh with `waitUntil`. A failed refresh does not extend the ten minutes. Without a usable key, requests receive 503 until the retry interval ends. Known keys still within those ten minutes remain usable.
- **What a change in Access does to someone already let in** is Access's to decide: a token stays good until it expires (the session duration of the application), so a person taken out of a policy can go on until then.
- `.limit(….per_client())` on such an API or form counts each person by `subject()`.
- **Cloudflare's plan has limits**: each person who logs in through Access uses a [seat](https://developers.cloudflare.com/cloudflare-one/team-and-resources/users/seat-management/), and the number of applications and policies has [a limit](https://developers.cloudflare.com/cloudflare-one/account-limits/).
- **It cannot be used with static generation or `.keep_across_deploys(…)`.** A page with both stops the build. Cloudflare serves a generated page without calling the Gate.
- **Not supported:** a WebSocket route cannot read `identity()` yet. A service token is refused with 403, since it is a program and not a person. Logging in with WARP or a one-time PIN has not been checked.

**To close a whole site**, protect the Worker in Cloudflare: in the dashboard, **Workers & Pages**, the Worker, the **Access** tab, **Protect this Worker behind Access**, **All traffic**. Nothing is written in Hermet for this. It covers every address of the Worker, preview URLs included, and also what the Gate never sees: files in `public/`, CSS, JS, images and generated pages. `cloudflare_access` on a page does not cover those. An application for a host name leaves the preview URLs open (seen on a deployed site on 2026-12-24: the files and pages without `cloudflare_access` answered there without a login). To know who asks on some pages, forms or APIs of a closed site, name the same application there with `cloudflare_access`.

**With WebSocket routes on a closed Worker**, take care. Cloudflare's documentation says that protection of a whole Worker does not support WebSocket connections and answers them 403. On one test site on 2026-12-24, a logged-in browser and a service token did connect. Hermet does not stop such a site, and does not promise that it works: check it on your own site, and again after a change at Cloudflare.

**On `hermet dev`** there is no Access, so no one is let in: these pages, forms and APIs answer 403. To open them as someone, name the person:

```sh
hermet dev --access-email clerk@example.com
```

Every request to the local site is then that person's, for every application of the site's team. `hermet dev` signs the token itself, with a key it makes in memory for the run, and answers the Worker's request for the team's keys. The Worker is the built one and checks this token as it checks a real one: it has no setting that turns the check off, and nothing of the stand-in is in what a deploy uploads. `subject()` is the same for the same address in every run. A token has one team. On a site with applications of several teams it is the team of the first page, form or API with `cloudflare_access` in the manifest, in the order written; the routes of the other teams answer 403, and `hermet dev` names those teams when it starts. No policy is looked at, so what your policies allow is seen on Cloudflare only.

### Redirecting by user preference

When links to a page sit inside HTML that is the same for everyone (a table of contents, references in body text, other sites), the links cannot be rewritten per user. To change the destination by a user's preference, add `redirect_with` to the page. The Gate calls it before requesting the page from the Shared Renderer entrypoint (after the `only_for` check).

```rust
.page(Page::at("/products", pages::product_list::page()).cache(Cache::Ttl(300)).redirect_with(prefer_list))

fn prefer_list(session: Option<&Session>, _params: &RouteParams) -> Go {
    match session.and_then(|s| s.value("list")) {
        Some("in-stock") => Go::to("/products/in-stock"),
        _ => Go::Stay,
    }
}

// The preference is changed in a form handler
ctx.sessions().set("list", "in-stock").await?;
```

- The function receives only the session and the path parameters (not `Deps`). Keep the preference in the session so that opening a page does not read the database.
- It can return only `Go::Stay` or `Go::to(path)` (a same-site 302 with `cache-control: no-store`). It cannot return a body.
- If the destination page also has `redirect_with`, the Gate follows the chain itself and redirects once, to the final destination. If the chain returns to a path already visited, exceeds 4 hops, or yields an invalid destination (one that fails the `LocalUrl` check, such as `//host`, an unencoded Japanese path, or a non-normalized path), the Gate logs it and does not redirect.
- The destination must be a public page that anyone may see, so that no personal data ends up in shared HTML.
- The preference is stored in the session (KV). It takes effect immediately in the data center that wrote it but can take about 60 seconds to reach the others.

### Languages of a site

A site in more than one language declares its languages as an enum. The derive checks each language when the site is compiled and writes what the site needs at run time.

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
pub enum Lang {
    #[locale(default)]
    En,                        // the tag "en", from the name
    Ja,
    #[locale(tag = "pt-BR")]   // a tag of more than one part is written
    PtBr,
    Ar,                        // right to left, from Unicode CLDR
    #[locale(tag = "ku", dir = "rtl")]
    Kurdish,                   // the site says the direction
}

let article = Lang::path("/articles/1")?;   // a path without a language, checked once
Lang::Ja.url(&article);                     // "/ja/articles/1"
Lang::En.url(&article);                     // "/articles/1": the default language has no prefix
Lang::urls(&article);                       // the URL in each language, in the order of the enum
```

- **Tag**: written with `tag = "…"`, or the variant's name when it is a language of two or three letters (`En` is `en`). It must have the form of BCP 47 (the standard for language tags, IETF BCP 47) and is written in its canonical case: `pt-br` becomes `pt-BR`. `Lang::Ja.tag()` is the value for `<html lang>` and `hreflang` (Hermet writes the [`hreflang` links](#canonical-urls-and-sitemapxml)), and `Lang::from_tag("PT-br")` finds a language ignoring case.
- **Prefix**: the first segment of the language's URLs, the tag in lowercase (`/pt-br/…`), as a `hermet::Prefix`. The default language has none (`/articles/1`); `#[locale(prefix = "all")]` on the enum gives it one too (`/en/articles/1`). The top page of a language is `/ja`, with no `/` at the end: for a page the Gate serves, that is the form it answers without a redirect (it redirects `/ja/` to `/ja`). Any other path keeps its spelling, a `/` at the end included (`/docs/setup/` is `/ja/docs/setup/`), since a public file or a generated page can be served at either form before the Gate.
- **Direction** (`Lang::Ar.dir()`, `Dir::Rtl`, for `dir` on `<html>`): what the site writes (`dir = "ltr"` or `"rtl"`; any other value does not compile), else from the data of Unicode CLDR (the Common Locale Data Repository), in this order: the script subtag of the tag (`az-Arab` is right to left, `ar-Latn` left to right); the likely script of the language in its region (`pa-PK` right to left, `pa-IN` left to right); the likely script of the language (`ar`, `he`, `fa`). A language that CLDR does not list is left to right. Hermet keeps the part of CLDR 49 it needs; the site's Wasm gets only the result for each of its languages, with no table and no code that decides.
- **Paths**: `Lang::path(…)` is a `PagePath<Lang>`, a path in no language. It refuses a path that does not start with a single `/`, that holds `\`, a control character, a space, `?` or `#`, that has a segment `.` or `..` (a browser would resolve `/ja/../about` to `/about` and lose the language), or whose first segment is a language's prefix (`/ja/articles/1` would get the prefix twice). The last two are checked on the path as a browser and the Gate read it, with `%xx` of letters, digits and `-._~` decoded: `/%2e%2E/about` is `/../about`, and `/%6Aa/about` is `/ja/about`. An accepted path keeps the spelling it was given. A refused path is an error (`PagePathRefused`) that `?` turns into an error of the load. A path of one language type is not accepted by the URLs of another: it does not compile.
- **A hand-written `impl Locale`** (without the derive) makes each prefix with `Prefix::new("ja")` in a `const`: an empty prefix, or one with anything but `a`–`z`, `0`–`9` and `-`, does not compile, so a URL never becomes `//docs`, another host. Outside a `const`, `Prefix::new` panics on such a prefix.
- **Mistakes that do not compile**: no default language, or two; two languages with one tag (`En` and `tag = "EN"`), which would answer one URL; a tag of a wrong form (`pt_BR`); a variant name that is not a language, without `tag`; a variant that holds a value.
- A site that declares no languages has none of this in its Wasm.

#### Serving a site in its languages

Serving a site in its languages needs the Cargo feature `locales` on the `hermet` dependency in the site's Cargo.toml (`hermet = { git = "…", tag = "…", features = ["locales"] }`; with Markdown, `features = ["markdown", "locales"]`). A site without the feature has none of the code below in its Worker. Without it, `.locales()`, `.only_in(…)`, `.unlocalized()`, a page, Server Island or form context with a language (`context::Page<Lang>`, `context::ServerIsland<Lang>`, `context::Form<Lang>`), `EmailLogin::with_locale` (`context::Login<Lang>`), `{hermet:lang}`, `{hermet:dir}` and `{hermet:lang-field}` do not compile, and the message names the feature to add. The language type itself (`#[derive(Locale)]`, `Lang::path`, the URLs, above) needs no feature.

The manifest declares the languages with `.locales()`; the type comes from the manifest's return type (`.locales::<Lang>()` is the same, and is the one to write in a manifest that uses `site.routes()`, below).

```rust
pub fn app() -> App<Lang> {
    App::new(hermet::generated!())
        .locales()
        .page(Page::at("/articles/{id}", pages::article::load).cache(Cache::Ttl(300)))  // /articles/1 and /ja/articles/1
        .page(Page::at("/campaign", pages::campaign::load).cache(Cache::Ttl(300)).only_in([Lang::Ja]))  // /ja/campaign only
        .page(Page::at("/legal", pages::legal::load).cache(Cache::Ttl(300)).unlocalized())  // one page, at /legal only
        .page(Page::at("/status", pages::status::load).until_deploy().unlocalized())  // its load reads Lang: the default
}

// pages/article.rs: a load that reads the language takes the site's type
pub async fn load(ctx: context::Page<Lang>) -> Result<Option<Article>> {
    let lang = ctx.locale();  // Lang::Ja for /ja/articles/1, the default language for /articles/1
    let here = ctx.url();     // the path this copy was asked for: /ja/articles/1
    // …
}
```

A page given as a closure takes the language type from the site: `site.routes()` once, after `.locales::<Lang>()`, and then `routes.shared(…)`, `routes.bundled(…)`, `routes.per_member(…)` or `routes.per_member_bundled(…)` on the path of each page. No page names the type.

```rust
pub fn app() -> App<Lang> {
    let site = App::new(hermet::generated!()).locales::<Lang>();
    let routes = site.routes();
    site.page(Page::at(routes.shared("/hello"), |ctx| async move {
        let greeting = match ctx.locale() {
            Lang::En => "Hello",
            Lang::Ja => "こんにちは",
        };
        Ok(Hello { greeting })
    }).cache(Cache::Ttl(300)))
}
```

- The type is written in `.locales::<Lang>()` here, because the compiler reads the closures before the return type of the function. In a function that takes the site, `fn blog(site: App<Lang>) -> App<Lang>`, `site.routes()` knows it.
- A closure that reads no language goes there too. A named `load` that takes `context::Page<Lang>` can; one that takes `context::Page` goes with the path alone, as above.
- A form given as a closure takes the language type from `routes.form(…)` ([below](#languages-of-a-site), "Forms in the language of their page").

What each page does in the languages:

- **Routes**: a page is written once, at its path without a language, and is served at the path of each language (`/articles/1`, `/ja/articles/1`). A page whose `load` reads no language (`context::Page`, without a type) is served the same way; one whose `load` reads `Lang` can be added only to an `App<Lang>`, and one of another language type does not compile. The prefix is matched as written in URLs, in lowercase: `/JA/about` is no language's path (404). Forms, APIs, webhooks and APIs for programs have one path and no language; a form can take the language of the page it was sent from (below).
- **A path without a language**, on a site with a prefix on every language (`#[locale(prefix = "all")]`): `/about` is redirected (302) to the page in the visitor's language, chosen from `Accept-Language` among the page's languages (`ja-JP` matches `ja`; `zh-Hant-TW` is looked up as `zh-Hant`, then `zh`, so it matches `zh-Hant` before `zh-Hans`), else the default language when the page is in it, else the page's first language. The redirect is per visitor, so it has `Cache-Control: private, no-store` and `Vary: Accept-Language`, and keeps the query. A path that is no page is a 404, with no redirect. For a page generated from a list (`.prerender_each`, below), the choice is among the languages the list wrote that URL in.
- **`.only_in([Lang::Ja])`**, written after the cache (`.cache(…)`, `.until_deploy()`): the page is served only at the paths of those languages. With `.only_in([Lang::Ja])` on a site with a prefix on every language, `/ja/campaign` is the page, `/en/campaign` is a 404, and `/campaign` redirects to `/ja/campaign` for every visitor. On a site whose default language has no prefix, `/campaign` is the default language's path, so it is a 404 when the page is not in that language. `.only_in([])` does not compile (when the code is built: `cargo build`, `hermet build`, `hermet check --full`).
- **`.unlocalized()`**: one page at its path only (`/legal`), in the site's default language. It is at no language's path: `/ja/legal` is a 404, and on a site with a prefix on every language `/en/legal` is a 404 too. It is cached once, at its path, and no other language's URL is made for it. Its `load` may read the language (`context::Page<Lang>`): `ctx.locale()` is the default language and `ctx.url()` the path itself (`/legal`); its Server Islands get the default language too. Its template keeps what it writes; `{hermet:lang}` in it is the default language. A page whose `load` reads another language type than the site's does not compile, unlocalized or not, and an unlocalized page cannot also be `.only_in(…)`, in either order.
- **`<html lang dir>`**: a template writes `<html lang="{hermet:lang}" dir="{hermet:dir}">`, and each copy of the page gets its language's tag and direction, written when the template is compiled (no HTML is read or rewritten at run time). The two placeholders are accepted only as the whole value of `lang` and `dir` on `<html>`; anywhere else the template does not compile. What each combination does:

  | Page | `lang`/`dir` written as text (`lang="en"`) | `{hermet:lang}`/`{hermet:dir}` |
  |---|---|---|
  | in each language (or `.only_in`) | refused when the server starts | the language of the path |
  | `.unlocalized()` | kept as written | the default language |
  | on a site without languages | as before | refused when the server starts (and in the render program, at build time) |

  The page a form's handler shows again (`InvalidPage`) writes the form's language when the handler takes it (`context::Form<Lang>`, below), and the site's default language otherwise.

- **Cache and purges**: the cache policy is the route's, the same in every language: one TTL, and one `.keep_across_deploys(version)`, for all of them; there is no setting per language. Each language's copy is its own entry in the cache, under its own URL, and is purged by its URL. A page marked `.unlocalized()` is one entry, at its path. A purge is `ctx.purge` as on any site, from a form, an API, a webhook or a queue's consumer, and `ctx.purge_later` from a scheduled job, with the purge queue (`App::purge_queue`) for one that was refused:

  ```rust
  let article = Lang::path("/articles/1")?;
  // The text of one translation changed: that language alone. The other languages' copies stay cached
  ctx.purge(&[Purge::Page(Lang::Ja.url(&article))]).await?;
  // A translation added or removed: the page in every language of the site (Lang::purges), so that each copy shows
  // it, and a 404 cached at the URL of the language that had no translation yet goes too
  ctx.purge(&Lang::purges(&article)).await?;
  ```

  Hermet fills the cache on demand. If only `/ja/articles/1` is requested, only the Japanese copy is rendered and cached. Each entry's TTL starts when it is cached. After a purge takes effect, the next request for that URL renders a fresh copy. `.keep_across_deploys(version)` preserves existing entries without creating missing ones.

  A page generated at build time is not in this cache, and a purge (`Lang::purges` included) does not change it: Static Assets serves the HTML the build wrote, and a new build and deploy updates it.

  | The page | When its HTML is made | How it is updated |
  |---|---|---|
  | Rendered on request (`.cache(…)`) | On the first request for each language's URL | Its TTL ends, or a purge |
  | `.prerender()` | At build time, in each of the page's languages | A new build and deploy |
  | `.prerender_each(paths)` | At build time, the URLs of the list only, each in the language the list wrote it in | A new build and deploy |

  A page kept across deploys is purged the same way. When to purge is the site's: a consumer that writes ten translations of a page can purge once, after the ten. Checked on `hermet dev` in the test site `examples/languages-checks`.
- **The kept HTML** (`.until_deploy()`, `.keep_across_deploys()`): the key of a kept page includes what the declaration of the languages decides (each language's tag, prefix and direction, and the default). A deploy that changes the declaration (the default language, a language added or taken out, their order, the form of the prefix, a tag or a direction) changes the key, so each kept page is rendered again on its next request. A page that `.only_in(…)` no longer lists in a language is a 404 at that language's path, and its kept copy there is not served.
- **Server Islands**: an Island whose render function takes `context::ServerIsland<Lang>` (or `context::ServerIslandWithQuery<Lang>`) reads the language of the page it is on with `ctx.locale()`: the language of the path, the default language on an `.unlocalized()` page. The Gate passes it to each Island of the request. An Island that takes no language (`context::ServerIsland`) is on any page, as before.

  ```rust
  pub async fn cart(ctx: context::ServerIsland<Lang>) -> Result<CartView> {
      let label = match ctx.locale() { Lang::Ja => "カート", _ => "Cart" };
      // …
  }
  ```

  A page is put together from templates and layouts that are written apart from the manifest, so the compiler does not compare an Island's language type with the site's. The manifest does, when it is complete: an Island of another language type (in the page, its layout, or a page added before `.locales()`), and one that takes a language on a site without languages, stop it. `hermet build` (and `hermet dev`, `hermet deploy`, which build first) reports it as `build.manifest`; `cargo build` and `hermet check --full` compile the code without running the manifest, so they pass it. Two types of the same name are two types. On the page a form shows for input that was not accepted, an Island that takes a language runs only on a page made with `ctx.invalid_page` (below): a template with one, given to `InvalidPage::of` or `InvalidPage::in_layout`, stops the build of the code (`cargo build`, `hermet check --full`, `hermet build`; `cargo check` does not build it).
- **Mistakes refused when the server starts**, whether `.locales()` comes before the pages or after: a route of the site at a language's path (`/ja/…`, which the routing never gives it), a file in `public/` at the path of a page in a language (`public/ja/about.html`, which Static Assets would serve before the page), and more than 64 languages.
- **Generated at build time** (`.prerender()`, `.prerender_each(paths)`): a page in languages is written once for each of its URLs, in the language of the URL, as the Shared Renderer would render it there. Its `load` reads that language and that URL (`ctx.locale()`, `ctx.url()`), and `{hermet:lang}` and `{hermet:dir}` are that language's.
  - `.prerender()` writes the page at its path in each of its languages: `/about` and `/ja/about`, or `/en/about` and `/ja/about` on a site with a prefix on every language.
  - `.prerender_each(paths)` writes the URLs of the list, and the list writes each URL in its language, with `Lang::url` (`Lang::Ja.url(&Lang::path("/posts/a")?)` is `/ja/posts/a`). A page of a list need not be in every language: a post written in Japanese only is listed at `/ja/posts/c` alone, and `/en/posts/c` is a 404, with no page of another language in its place. A URL of a language the page is not in (`.only_in(…)`) stops the build, and so does, on a site with a prefix on every language, a URL that names no language. An `.unlocalized()` page lists its URLs without a language, as on a site without languages; one of them at a language's path (`/ja/about` from `/{section}/about`) stops the build, because Static Assets would serve the file before the pages of that language at that path. The pages of a folder of Markdown are in the language of their folder (below).

  ```rust
  // .page(Page::at("/posts/{slug}", pages::post::load).prerender_each(posts::urls))
  // posts.rs (examples/languages): each post, in the languages it was written in
  pub fn urls() -> Vec<String> {
      POSTS.iter().flat_map(|post| post.texts.iter().map(|(lang, _, _)| url(post.slug, *lang).as_str().to_string())).collect()
  }

  pub fn url(slug: &str, lang: Lang) -> Url {
      lang.url(&Lang::path(&format!("/posts/{slug}")).expect("a path without a language"))
  }
  ```

  - On a site with a prefix on every language, a path without a language (`/posts/c`) is redirected to one of the languages the list wrote that URL in, chosen from `Accept-Language` as above, and is a 404 when the list wrote it in none. The list is not in the Worker (it runs at build time only), so static generation puts the languages of each URL of the lists into the Worker as a file of its own: `hermet-langs.bin`, with `hermet-langs.js`, which reads it and which the main module imports. The record of the build (`.hermet/build-record.json`) has both, so `hermet deploy --no-build` and `hermet dev --no-build` refuse them when they changed since the build. A Worker built without them (by other means than `hermet build`) answers such a path with an error, not with a 404: a missing record is not a missing translation. Each URL takes its own length plus 6 bytes in the file, and one byte more per 8 languages.
  - A list can write a URL as a file in one language and as a folder in another (`/en/posts/a` and `/ja/posts/a/`). The two are one URL without a language: the language is chosen among both, and the redirect goes to the URL written in that language (the one without a `/` at its end when the list wrote both).
  - The record is checked twice. When static generation places it: its form, each path in UTF-8 and after the one before it in the order of their bytes (so no path twice), and each mask naming only the site's languages; a record that fails stops the build. When the Worker starts: its form and the order of its paths again, which the lookup needs (measured in Node.js, the module runs in about 18 ms with 100,000 URLs, 12 ms of it for the order, and in about 1 ms with 1,000); a record that fails makes each such path an error. At each lookup: that the record was written for the site's number of languages, before it is searched, so that a record of other languages is an error for a path it has and for one it does not have; and the mask that is found.
  - On a site whose default language has no prefix, the path without a language is the default language's URL, which Static Assets answers when it was generated, and the Gate answers 404 when it was not: the record is not read for it. Such a site gets the file only when a login flow's `then` is a URL of a list, and it then has only the URLs of `then` (below). A site without languages, and one with no list of pages in languages and no folder of Markdown, get none.
  - The two names are Hermet's in the folder of the main module. A build takes out or replaces only the files Hermet wrote there (a record that begins with `HMLR` and can be read in its form, and a module whose first line names hermet build); a file of one of those names that the site's build wrote is left as it is, and so is the main module's import of it. On a site that gets the record, such a file stops the build, with its path: rename it in the site's build.

- **A folder of Markdown** (`App::markdown`, with `features = ["markdown", "locales"]`): on a site that declares its languages (`.locales()`), the folder has a folder per language, named with the language's tag as the site declares it (`en/`, `ja/`, `pt-BR/`). At its root there is nothing else but `layout.html` and `style.css`, which are for the pages of every language.

  ```text
  content/docs/        .markdown(hermet::markdown!("content/docs").at("/docs/"), hermet::markdown::page)
    layout.html        optional, for every language
    style.css          optional, for every language
    en/index.md        /docs/          (/en/docs/ with a prefix on every language)
    en/setup.md        /docs/setup/
    ja/index.md        /ja/docs/
    ja/setup.md        /ja/docs/setup/
  ```

  - The URL of a page is its path in its language's folder, at `.at(…)`, with the language's prefix: `ja/setup.md` is `/ja/docs/setup/`.
  - **A translation is the file at the same path in each language's folder**: `en/setup.md` and `ja/setup.md`, or `en/setup/index.md` and `ja/setup/index.md`. `en/setup.md` and `ja/setup/index.md` would be one page (`/docs/setup/`) from two paths, and they stop the build, with both files named.
  - Each page is written in its language: the standard layout's `<html lang dir>`, `{hermet:lang}` and `{hermet:dir}`, and `{hermet:lang-field}` in the template of a page function of the site's own. A `layout.html` writes `<html lang="{hermet:lang}" dir="{hermet:dir}">`; on a site without languages the two stop the build, as in a template.
  - The list of pages (`pages()`), the pages before and after (`previous()`, `next()`), `{nav}` and `{pagination}` are those of the page's language. Without `.labels(…)`, the words Hermet writes in `{nav}` and `{pagination}` (`Pages`, `Previous and next`, `Previous`, `Next`) are English, and Hermet marks them with `lang="en"` on non-English pages (restoring the page's language on the links). To write them in each language, give `.labels(|lang| …)` to the folder, returning a `hermet::markdown::Labels` for each language (a `match` on the site's `Lang` with no `_` arm, starting from `Labels::ENGLISH` or `Labels::new().nav("…").pagination("…").previous("…").next("…")`). Passing a single `Labels` value on a site with languages does not compile. On a folder with a page function of the site's own, `.labels(…)` is not used and the build writes a warning. The standard skip link (`Skip to main content`) and footnote labels (`Footnotes` and `Back to reference N`) are marked as English. The notes inherit the document language.
  - A page function of the site's own takes `&MarkdownPage<Lang>`. `page.locale()` is the page's language, and `page.url_in(Lang::Ja)` is the URL of the same file in another language (`Some("/ja/docs/setup/")`), or `None` when that language has no such file: for a link to the page in another language. It is worked out at build time, and the Worker keeps nothing of it.
  - **A page missing in a language** (`setup.md` in `en/`, and not in `ja/`) is not generated in that language: its URL there is a 404. A page that is a draft in a language (`draft = true`) is missing there too. The build writes a warning that names the file and the languages it is written in, and says which ones are drafts. `hermet::markdown!("content/docs").at("/docs/").require_all_languages()` makes a missing page stop the build instead, with what to do: write the file, or publish the draft. On a site without languages the setting does nothing, and the build says so with a warning.
  - **Links**: a relative link (`setup.md`, `../guide/setup.md#install`) is to a page of the same language. One to a file the language does not have stops the build, and the message gives the page's URL in a language that has it; one that leaves the language's folder (`../en/setup.md`) stops it too. To link to a page in another language, write its URL (`/ja/docs/setup/`): a link by its path is checked against the pages of every language. On a site with a prefix on every language, a link to a heading by the path without a language (`/docs/setup/#install`) stops the build, and the message gives the URL in a language whose page has that heading (`/en/docs/setup/#install`): the visitor is sent to the page in a language chosen for them, and its headings are that language's. The path alone (`/docs/setup/`) is a link to the page in the visitor's language.
  - **What stops the build at the root of the folder**: a `.md` file (move it into the folder of its language), a folder that is no language of the site (`guide/`: move it into the folder of its language), and a folder whose name is a tag in another case (`JA/` for `ja`: rename it). `layout.html` or `style.css` inside a language's folder stops it too. A folder of pages is never read as pages in no language.
  - **A path without a language**, on a site with a prefix on every language (`/docs/setup`): redirected (302) to the page in one of the languages the folder has it in, chosen from `Accept-Language` as for a page of a list, and a 404 when no language has it. The languages of each page go into the record of languages (`hermet-langs.bin`, above), which such a site gets even when the folder has no page. The Worker looks a path up in it only when no route answers the path and the path is under a folder's `.at(…)`. The Gate first sends a path with a `/` at its end to the path without it (308), so `/docs/setup/` is redirected twice. On a site whose default language has no prefix, the path without a language is the page in the default language, which Static Assets serves: there is no record for it and no redirect.
  - `sitemap.xml` lists each page in each language it is written in, and no URL of a page missing in a language. With a public origin, a page in more than one language names each of them with `hreflang` ([canonical URLs and `sitemap.xml`](#canonical-urls-and-sitemapxml)).
  - **A folder of a site without languages, when the site declares its languages**: move its files into the folder of the default language (`content/docs/en/`), keep `layout.html` and `style.css` at the root, and give the page function of the site's own `&MarkdownPage<Lang>`. On a site whose default language has no prefix, the URLs of the default language stay as they were.

- **Words in each language**: Hermet has no file of translations. The words a page shows in each language are the site's Rust: a `match` on the language. For a few words, write it where they are used and give the result to the template; when they are used in more places, move it into a method of the language type:

  ```rust
  // In a load: few words, where they are used. The template writes <a href="{next_url}">{next_label}</a>
  let next_label = match ctx.locale() {
      Lang::En => "Next article",
      Lang::Ja => "次の記事",
  };

  // Used in more places: a method of the language type
  impl Lang {
      pub fn next_article(self) -> &'static str {
          match self {
              Lang::En => "Next article",
              Lang::Ja => "次の記事",
          }
      }
  }
  let next_label = ctx.locale().next_article();
  ```

  - Write no `_ =>` arm. Then a language added to the type (`Lang::Fr`) is a compile error (`E0004`, non-exhaustive patterns) at each `match` with no words for it, until they are written; with a `_` arm the site compiles and shows another language's words. The compiler checks that every language has its words, not that they are a good translation.
  - The language is the same value in a page, a Server Island, a form's handler (`context::Form<Lang>`) and the functions of a login (`context::Login<Lang>`, below). Hermet's reasons for a field of a form are put in the site's words with `FormState::worded` (below).
- **Forms in the language of their page**: a form keeps one path (`/contact`), and the page it was sent from tells the handler its language. The template writes `{hermet:lang-field}` in the form, and the handler takes `context::Form<Lang>`:

  ```html
  <form method="post" action="/contact">{hermet:lang-field}
  <input name="name" value="{name}">
  {name_error}
  </form>
  ```

  ```rust
  // .form(Form::at("/contact", contact::receive))
  pub async fn receive(ctx: context::Form<Lang>, form: FormData) -> Result<Redirect, Reject> {
      match form.read::<Contact>()? {
          Ok(contact) => {
              // …
              let thanks = ctx.locale().url(&Lang::path("/thanks")?);  // /ja/thanks
              Ok(Redirect::to(LocalUrl::new(thanks.as_str()).ok_or(Reject::BadRequest)?))
          }
          // The page again (422), in the form's language, with the reasons in it
          Err(state) => Err(Reject::Invalid(ctx.invalid_page(&ContactView::of(&state.worded(wording(ctx.locale())))))),
      }
  }

  // Hermet's reasons are in English (`Reason::text`). `FormState::worded` puts them in the site's words: `None` keeps
  // Hermet's
  fn wording(lang: Lang) -> impl Fn(&str, &Reason) -> Option<String> {
      move |field, reason| match (lang, field, reason) {
          (Lang::Ja, "name", Reason::Missing) => Some("お名前を入力してください。".into()),
          (Lang::Ja, _, Reason::TooLong { max }) => Some(format!("{max}文字以内で入力してください。")),
          _ => None,
      }
  }
  ```

  - **A handler written as a closure** says on the path that it reads the language, with `routes.form(…)`, and names no type:

    ```rust
    let site = App::new(hermet::generated!()).locales::<Lang>();
    let routes = site.routes();
    site.form(Form::at(routes.form("/contact"), |ctx, form| async move { /* ctx.locale() is a Lang */ }))
        .form(Form::at("/newsletter", |ctx: context::Form, form| async move { /* reads no language */ }))
    ```

    The path alone with no type (`Form::at("/contact", |ctx, form| …)`) is for a site without languages. After `.locales::<Lang>()` it does not compile (`type annotations needed`), so when a site gets languages, each closure registered after that line becomes one of the two above. A form registered before `.locales::<Lang>()` is one that reads no language, and still compiles.

    `routes.form(…)` does not compile on a site without languages, whose templates cannot write `{hermet:lang-field}`. If it did, the same line would go on compiling after `.locales::<Lang>()` was written above it, and the form would answer 400 to everyone.
  - `{hermet:lang-field}` writes `<input type="hidden" name="hermet-lang" value="ja">`, with the language of the page being written. It is written once, as the content of a `<form method="post">` of the same file: outside a form, twice in one form, or in a form that does not send POST, the template does not compile. It has the page's language in the page's template, in a part its `load` renders itself (`Markup::of`), in a Server Island's view, and in the page a form shows again from `ctx.invalid_page`.
  - **Where no page's language is known** (a view rendered by a form's handler that takes `context::Form` without a language, by an API, or by a queue's consumer), the field does not write the default language: it writes nothing, and the reason goes to the log. Each request's work keeps its own record of it, across its awaits, so another request's answer is not changed. What the record changes:
    - The page a form shows again with the field: 500, and the reason in the log. A page whose form is refused is not shown.
    - A Server Island that writes the field fails, as one that returns an error does: logged, and its placeholder is kept.
    - A redirect, or an API's answer, is left as it is: the handler may already have written something, and a 500 would have the visitor send it again.
    - A page generated at build time with the field (`.prerender()`, a page of Markdown, `hermet::write_prerendered` in a render program): static generation stops at that page, and writes nothing for it.
    - A page whose template writes the field, on a site that declares no languages: refused when the manifest is complete (`hermet build`), as `{hermet:lang}` is.
    - A page the Shared Renderer renders with the field, on a site that declares no languages (its `load` renders a part with it, which the manifest does not see): 500 and `no-store`, with the reason in the log, so the page is not cached with a form that would be refused.
  - The Gate reads the field before it calls the handler. Missing, empty, sent twice, or not a tag of the site as Hermet writes it (`ja`; not `JA`, `ja-JP` or `/ja`): 400, and the handler is not called. The handler gets the form's values without the field. The checks of every form (the Origin, the size and type of the body, `only_for`, the limits) are as on any form.
  - **`ctx.locale()` is for what the answer shows**: the words of a message, the page to send the visitor to. The field comes from the browser, so a visitor can send any language of the site, whatever page they were on. Being typed, the language is always one of the site's; it is not proof of what the visitor's page was, so it does not decide who may do what (the session and `only_for` do), nor a price or another decision of the site. A redirect is made from the typed language and a path (`Lang::url`), not from what was sent.
  - `ctx.invalid_page(&view)` and `ctx.invalid_page_in_layout(view, layout)` write the page in the form's language (`{hermet:lang}`, `{hermet:dir}`, `{hermet:lang-field}`), and its Server Islands run in it: an Island that takes `context::ServerIsland<Lang>` can be on it. `InvalidPage::of` and `InvalidPage::in_layout` are as before.
  - `ctx` has the methods of `Deps` (`ctx.bindings()`, `ctx.sessions()`, `ctx.purge(…)`) and the visitor's session (`ctx.session()`).
  - A form whose handler takes `context::Form` without a language is as on a site without languages: it reads no language, its values are as they were sent (a field named `hermet-lang` included), and the page its handler shows again writes the site's default language for `{hermet:lang}`.
  - Checked on `hermet dev` in the test site `examples/languages-checks`: the field in the form, in a part of the `load` and in an Island, in each language; a redirect to the thanks page in the form's language; the page again in Japanese with the Japanese reasons, and in English with Hermet's; the 400s; the 500 for an Island of another language type, with neither Island run; and the field where no language is known (a 500 for the page shown again, the redirect and the API's answer left as they are, the Island failed with its placeholder kept).
- **Logging in by email in the visitor's language** ([`EmailLogin`](#logging-in-with-a-code-sent-by-email)): the flow takes the language with `.with_locale::<Lang>()`, given right after `EmailLogin::new`. Its two pages are pages in languages like any other (`/login/code`, `/ja/login/code`), and each of its two forms keeps one path, without a language: both templates write `{hermet:lang-field}` in their form, whose `action` is the path without a language (`/login`, `/login/code`).

  ```rust
  .guest_redirect("/login")                    // a path without a language: a guest goes to the page in theirs
  .email_login(
      EmailLogin::new(DB, MAIL)
          .with_locale::<Lang>()               // first: the functions below take the language
          .secret("LOGIN_KEY")
          .from_var("LOGIN_FROM")
          .ask(Page::at("/login", pages::login::load).until_deploy(), pages::login::refused)
          .code(Page::at("/login/code", pages::code::load).until_deploy(), pages::code::refused)
          .message(members::message)
          .member(members::of)                 // as before: it takes no language
          .then("/account"),                   // a path without a language
  )

  // context::Login<Lang>: the language of the form that was sent
  pub fn refused(ctx: context::Login<Lang>, typed: &str, next: Option<&LocalUrl>) -> InvalidPage {
      ctx.invalid_page(&LoginView::again(ctx.locale(), typed, next))
  }

  pub fn message(ctx: context::Login<Lang>, code: &LoginCode) -> LoginMessage {
      match ctx.locale() {
          Lang::Ja => LoginMessage::new("ログインコード", format!("コード：\n\n{}\n\n{}分間、1回だけ使えます。\n", code.digits(), code.minutes())),
          _ => LoginMessage::new("Your login code", format!("Your code:\n\n{}\n\nIt can be used once, for {} minutes.\n", code.digits(), code.minutes())),
      }
  }
  ```

  | What | In the language of |
  |---|---|
  | A guest sent to the login page from a page with `only_for` | The page they opened: `/ja/account` sends them to `/ja/login?next=/ja/account`. From a page marked `.unlocalized()`, and from a path that is no page in a language, the default language's |
  | A guest who sends a form with `only_for` | The page the form was sent from, by the path of its Referer: the body, where the form's language is, is not read before `only_for`. Without a Referer of this site, the default language's (`?next=/`) |
  | The page shown again for what is not an address (422), the email, and the code page the browser is sent to | The first form's field |
  | The page shown again for a wrong or gone code (422) | The second form's field |
  | The page after the login | `next` as it was sent: it has its language, or it is a page at its path only. Without `next`, the page of `then` in the second form's language |

  - `ctx.locale()` gives the language; `ctx.invalid_page(&view)` and `ctx.invalid_page_in_layout(view, layout)` write the page shown again in it (`{hermet:lang}`, `{hermet:dir}`, `{hermet:lang-field}`), as a form's `context::Form<Lang>` does. `member` is as before: who an address is does not depend on the language.
  - A page in some languages only (`.only_in(…)`): the code page and the page of `then` are in the form's language when the page is in it, else in the default language, else in the first language the page is in. A `then` that is a page marked `.unlocalized()`, or a path that is no page of the manifest, stays as it is written.
  - A `then` with a query or a fragment (`/account?tab=settings`): the page is found by its path, and the query and the fragment are kept (`/ja/account?tab=settings`).
  - A page of `then` generated from a list (`.prerender_each`) is in the languages the list wrote its URL in. The browser is sent to it in exactly the form's language when the list wrote it (not another region of the same language: `pt-BR` does not go to `pt-PT`), else in the default language, else in the first in the order of the enum, from the record the redirect of a path without a language reads (above), when the browser is sent there. On a site whose default language has no prefix, the record has only the URLs of `then`: a post the list wrote in Japanese only is sent to at `/ja/posts/a`, not at `/posts/a`, which is a 404. When the list wrote it in none, or the record cannot be read, the URL stays as written, and the Gate answers there as for any visit (a 404, or the error of the record).
  - The field is checked as on any form with a language (above): missing, empty, sent twice, or not a language of the site is 400, before an email is sent, a code is counted or a code is used. The Origin and the limits given with `.limit(…)` come first, as on a site without languages.
  - The path given to `App::guest_redirect` and the one given to `then` are written without a language: one that starts with a language's prefix (`/ja/login`) stops the Worker when the manifest is built, and the message gives the path to write. On a site with a prefix on every language, it is still `/login`, and the default language's page is `/en/login`.
  - The login link of an Island (`ctx.login_url()`) is in the language of its page, and there is none on the login page, in any language.
  - `with_locale` comes before `.message(…)`: given after it, the Worker stops when the manifest is built, since the function given to `message` would not take the language. A language type that is not the site's, and `with_locale` on a site without languages, do not compile. After `with_locale`, a function that does not take `context::Login<Lang>` does not compile; without it, the functions and closures written before work as they are.
  - **Without `with_locale`** on a site with languages, the flow is as on a site without languages: its functions take no language, and its forms read no field (as a handler that takes `context::Form`). The guest redirect and the login link are still in the language of the page (`/ja/login` from `/ja/account`), and the login page and the code page answer at their URL in each language. What follows the first form is in the default language: the page shown again (422, `{hermet:lang}` is the default language's), the email, the code page the browser is sent to (`/en/login/code` on a site with a prefix on every language), the page shown again for the code, and, without `next`, the page of `then`. Its two templates do not write `{hermet:lang-field}`: in the page shown again no language is known, which makes it a 500 (above).
  - Without the feature `locales`, and on a site without languages, nothing changes for a flow: the declaration and its functions are as they were.
  - Checked on `hermet dev` in `examples/languages-checks`: the guest redirect from a page in Japanese, in English and at its path only; the login page of a form with `only_for`, from the Referer and without one; the 400s of the field in both forms, with neither an email sent nor a code counted (more than the 5 of each); the page shown again, the email and the code page in the first form's language, a wrong code in the second form's; `next` in another language, and at a path only, kept as it was sent; and a flow without `with_locale` on the same site.
- **When a language type that does not match is caught**:

  | What does not match | Caught |
  |---|---|
  | A form's handler (`context::Form<Other>`) and the site's type | When the code is compiled (`cargo check` included) |
  | A Server Island of a page and the site's type | When the manifest is complete: `hermet build` (`build.manifest`) |
  | A Server Island of the page a form shows again (`ctx.invalid_page`) and the form's type | At run time, when the answer is made: 500, and the reason in the log |

  The last is the one caught at run time: the page is made by the handler, which the manifest does not run, and its template is written apart from the site's type. Every Island of the page is compared before the first one runs, and none runs when one does not match. `TypeId` compares them, so two types of the same name are two types.

### Forms, APIs, and cache purge

```rust
pub async fn add(ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
    let id = form.get("product_id").ok_or(Reject::BadRequest)?;
    // … change data …
    let _ = ctx.purge(&[Purge::Tag(format!("product-{id}"))]).await?;  // purge the cached shared HTML (if rate-limited, wait for the TTL)
    Ok(Redirect::to(LocalUrl::new(&format!("/products/{id}")).unwrap()))  // 303
}
```

- The handler can be a closure, which needs no types: `Form::at("/cart/add", |ctx, form| async move { … })`. On a site with languages it says whether it reads the language ([Languages of a site](#languages-of-a-site)).
- A form that changed something returns a `Redirect` (303). For an input it did not accept, it may return the page instead (`Reject::Invalid`, 422, below); it has no other way to return HTML.
- **The destination is normally a same-site path.** `Redirect::to` accepts only a `LocalUrl` (`LocalUrl::new("/products/1")`: starts with `/`, contains no `//host` or `\`, printable ASCII only; pass non-ASCII paths percent-encoded). For a user-supplied return destination such as the login `next`, use `form.get("next").and_then(LocalUrl::new)`. An external URL does not fit the type, so passing another site as the return destination is caught at compile time.
- **To redirect to another site, use the differently named entry point**: `Redirect::external(ExternalUrl::https("https://pay.example/…")?)` (a checkout URL returned by a payment service, an identity provider configured by the site, and so on). `ExternalUrl` checks only that the URL is https. Whether the destination can be trusted is your decision. Never pass a user-supplied value straight through (that is an open redirect).
- **Declare in Cargo.toml which external sites a form may redirect to.** The CSP `form-action` directive also applies to the redirect that follows a form submission, so without the declaration the browser blocks the 303 from `Redirect::external`.

  ```toml
  [package.metadata.hermet]
  form_redirects = ["https://pay.example.com"]
  ```

  - Only HTTPS origins are allowed (`https://`, a host name, and a port if needed). Paths, queries, `#`, `*`, user names, and IP addresses (including forms like `0x7f.0x1`) fail the build. The build parses with the same URL parser as the runtime (the `url` crate): it lowercases, drops `:443` and a trailing `/`, and converts internationalized domain names to their `xn--` form.
  - **The declaration goes into `form-action` on every page of the site.** There is one CSP for the whole site, so a form on any page can submit directly to a declared destination (this cannot be scoped per page).
  - Hermet checks the origin of a form's 303 destination against the same list. For an undeclared external destination it returns 500 instead of redirecting and logs only the destination's origin (the path and query may contain payment IDs and the like).
- `LocalUrl` is a different type from the `Url` used in links (`href`). To use the same destination in a link, convert it with `.to_url()`.
- Paths for `Form::at`, `Form::upload` and `Api::post` must be fixed (a path containing `{id}` stops the Worker at startup). Send the target ID in the body. A GET to a path that has only a form or an API returns 405 (`Allow: POST`).
- The Gate checks every POST before the handler runs. Using `Sec-Fetch-Site` (or `Origin` if it is absent), it rejects anything not from the same origin with 403.

**JSON API (`Api::post`)**

```rust
// Manifest. logged_in: a guest gets 401, and the handler is not called
.api(Api::post(logged_in("/api/cart"), api::cart::add_json))

#[derive(serde::Deserialize)]
pub struct AddRequest { product_id: String, qty: Option<u32> }

#[derive(serde::Serialize)]
pub struct AddResponse { count: u32 }

// POST /api/cart {"product_id":"1","qty":2} → {"count":3}
pub async fn add_json(ctx: context::LoggedInApiPost, body: ApiBody) -> Result<Json<AddResponse>, Reject> {
    let req: AddRequest = body.json()?;          // 400 if the body is not valid JSON for this type
    let count = add_item(&ctx, &ctx.session().user.id, &req.product_id, req.qty.unwrap_or(1)).await?;
    Ok(Json::new(AddResponse { count }))         // 200, application/json
}
```

- **Who may call it is written on its path**, and with it what the handler receives:

  | Path | Who may call it | The handler's `ctx` |
  |---|---|---|
  | `"/api/vote"` | Whoever asks, a guest included | `context::ApiPost`: `session()` is an `Option<&Session>` |
  | `logged_in("/api/cart")` | A logged-in user; a guest gets 401 | `context::LoggedInApiPost`: `session()` is a `&Session` |
  | `only_for([EDITOR], "/api/approve")` | These member types; a guest gets 401, another member type 403 | The same |
  | `cloudflare_access(STAFF, "/staff/price")` | A person [Cloudflare Access](#pages-forms-and-apis-for-people-let-in-by-cloudflare-access) let in; anyone else gets 403 | `context::AccessApiPost`: `identity()`, and no `session()` |

  The Gate decides right after the Origin check, before it looks at the body's size or type. A closure needs no types: `Api::post(logged_in("/api/cart"), |ctx, body| async move { … })`. The functions are in `hermet` (`use hermet::{cloudflare_access, only_for, logged_in};`), and a [GET API](#api-get-kinds) takes the same three.
- `ctx` (`use hermet::context;`) is what the handler may do: `session()`, `bindings()`, `shared()`, `cookie(name)`, `sessions()`, `purge(…)`, `email(…)`, `queue(…)`, `ai(…)`, `room(…)`, `limit(…)` and `limit_exact(…)`. What was sent is the argument after it.
- The body is received as `application/json`; `body.json()` deserializes it into a `serde::Deserialize` type that you define.
- Return `Json::new(value)`, where the value is a `serde::Serialize` type. `.set_cookie(…)` can attach a cookie. The response carries `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, and `Content-Type: application/json`.
- To reject a request, return a `Reject`: `BadRequest` 400, `Login` 401, `Forbidden` 403, `NotFound` 404, `TooManyRequests` 429, `RetryAfter(seconds)` 429 with a `Retry-After` header (for a limit whose end is known: `ctx.limit_exact` returns it), `Internal(e)` 500 (the reason goes only to the log), `Unavailable` 503 (something the request needs does not answer now: `ctx.limit_exact` returns it when D1 cannot count). Values may be added later (the enum is `#[non_exhaustive]`), so a `match` on a `Reject` in a site needs a `_ =>` arm; a `match` that lists every value does not compile.
- **An input the form does not accept: `Reject::Invalid`, the page again, 422.** A form that saved something answers 303, so that a reload does not send it twice. A form that saved nothing has no such reason, and a redirect would lose what was typed. Its handler may answer with the page itself, the form holding the input and the reasons:

  ```rust
  pub async fn receive(_ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
      let input = match form.read::<ContactInput>()? {                      // the declared rules (below); ? is a broken body, 400
          Ok(input) => input,                                               // the checked input: input.name, input.message
          Err(state) => {
              let page = HomeView::with(ContactFormView::of(&state));       // the page's own view, with the values and the reasons
              return Err(Reject::Invalid(InvalidPage::of(&page)));
          }
      };
      // … save input, then
      Ok(Redirect::to(LocalUrl::new("/thanks").ok_or(Reject::BadRequest)?))
  }
  ```

  - `InvalidPage::of(&document)` takes a view that is a whole document; `InvalidPage::in_layout(view, layout)` puts a view in the site's layout, as `PageBody::layout` does for a page (the same `layout` function).
  - The Gate renders it for this one response: status 422, `Cache-Control: private, no-store`, the site's CSP. The Shared Renderer and its cache are not involved, so the HTML may hold what this visitor sent. The view is an ordinary template: the input is escaped like any other value. The checks a page from the Shared Renderer gets run here too (placeholders against the wired Islands, the place of `{hermet:head}`).
  - The form is in the HTML as rendered, so it is there **without JS**: forms already worked without JS on the way in (PRG), and this is the same on the way back. The document's Server Islands (a header that shows who is logged in) run and arrive as on any page: they still need JS, so with JS off the header of a 422 page is the guest's.
  - **This is the only place the Gate renders a page**, and it is closed by the types: only the `Err` side of a form's handler reaches it, the status is always 422, and nothing of it is a route of the manifest (no GET, nothing cached). Saving something and then returning it would let a reload save twice: return it only for an input that changed nothing. Hermet cannot check that; the 303 on success is still the rule.
  - **The page's Islands get no path values.** A form's path is fixed (no `{param}`), so `RouteParams` is empty for the Islands of the page shown. That fits the form's own page, or a page whose Islands read no `{param}`. It does not fit a page of another path whose Islands read its values: a product page (`/products/{id}`) shown by a form at `/cart/add` would have Islands that do not know the product. The shop's form does not use it for that reason, and because there is no typed text to keep there: when a product turns out to be sold out it adds nothing and answers the usual 303, without purging (`examples/shop/src/api/cart.rs` says why).
  - From an API it is a bare 422 (an API answers data, not pages; `tests/only-for.mjs` of the knowledge base checks it). A site can still show errors in place with a Client Island and `Api::post`; the two do not exclude each other.
  - `examples/min-form` (no login) and the knowledge base's posting form (in the layout, with the header Island) use it. The knowledge base first kept a refused input in a table and showed it on a second page through a Server Island, because a form could answer only 303: 184 lines of the sample went away with this.
- **A form's input as a type: `#[derive(hermet::FormInput)]`.** The fields of a form are declared as a struct, with the rules on them. `form.read::<T>()` reads the body into it and checks the rules; the handler gets the checked input, or the values as sent with the reason of each field, ready for the page's template.

  ```rust
  #[derive(hermet::FormInput)]
  #[form(id = "contact")]                 // optional: the form's name in the IDs of its reasons
  pub struct ContactInput {
      #[field(required, max = 100)]
      name: String,
      #[field(required, email)]
      email: String,
      #[field(max = 2000)]
      message: Option<String>,
      #[field(min = 1, max = 10)]
      seats: u8,
      #[field(one_of("mail", "phone"), name = "reply-by")]
      reply_by: String,
      #[field(required)]
      terms: bool,
      #[field(max = 3)]
      topics: Vec<String>,
      #[field(hidden)]
      event: u64,
  }
  ```

  | Type | Reads | Rules |
  |---|---|---|
  | `String` | the first value, without the spaces around it, line ends as `\n` | `required`, `min`, `max` (characters), `email`, `one_of(…)`, `raw` (as sent), `secret` (not shown again), `hidden` |
  | `Option<String>` | the same; `None` when nothing was entered | `min`, `max`, `email`, `one_of(…)`, `raw`, `secret` |
  | `i8` … `i64`, `u8` … `u64` | a whole number (digits, with an optional sign); nothing entered is a reason | `min`, `max` (the value), `hidden` |
  | `Option<` a number `>` | the same; `None` when nothing was entered | `min`, `max` |
  | `bool` | a checkbox: `true` when the name was sent | `required` (must be checked) |
  | `Vec<String>` | every value of the name, trimmed, without the empty ones | `required` (at least one), `min`, `max` (how many), `one_of(…)` (each) |

  - `name = "…"` gives the form's name of a field when it is not the Rust name. A type or a rule that is not in the table, or a rule on a type that does not take it, is a compile error at that place.
  - **Lengths are counted in characters**, after the spaces around the text are taken off and `\r\n` is made `\n` (a browser's `maxlength` counts UTF-16 code units, so it never lets through more than `max`). A rule other than `required` applies to what was entered: a `String` without `required` may be empty. `email` checks the shape only (one `@`, a domain with a dot, no spaces; at most 254 characters) and keeps the address as typed.
  - **Every field is checked**, and each field that fails gets one reason, its first. `form.read::<T>()` returns `Ok(Ok(input))`, or `Ok(Err(state))` with a `FormState`.
  - **400 or 422.** A person can correct what they typed, so a rule that is not met is a reason shown with the form (422). A field marked `hidden` is one the page itself sends (`<input type="hidden">`): when it is missing or breaks its rules, the request did not come from the form as written, and `read` returns `Err(Reject::BadRequest)` (400), which `?` passes on. A text field whose name was not sent is the same as an empty one (a checkbox that is not checked sends nothing, so a missing name cannot be an error in general).
  - **`FormState` is what the form shows**: the values and, for a field that was not accepted, its reason. `T::blank()` is the state of the empty form (the page's `load`), and `Err(state)` the one to show again, so the view is built one way:

    ```rust
    pub struct FieldError { pub id: String, pub message: String }           // the site's one component for a reason
    hermet::template!(FieldError, "components/field_error.html");            // <p class="field-error" id="{id}">{message}</p>

    impl ContactFormView {
        pub fn of(state: &hermet::FormState) -> Self {
            let error = |id, message| FieldError { id, message };
            ContactFormView {
                name: state.value("name"),                              // as sent (not trimmed)
                name_id: state.field_id("name"),                        // "name", or "contact-name" in a named form
                name_hint_id: state.hint_id("name"),                    // "name-hint"
                name_invalid: state.invalid("name"),                    // "true" / "false", for aria-invalid
                name_described_by: state.described_by_hint("name"),     // for aria-describedby: the hint, then the reason
                name_error: state.error("name", error),                 // Markup: none, or one FieldError
                // … the same lines for each field
            }
        }
    }
    ```

    ```html
    <label for="{name_id}">Name</label>
    <input id="{name_id}" name="name" value="{name}" required maxlength="100" aria-invalid="{name_invalid}" aria-describedby="{name_described_by}">
    <p class="field-hint" id="{name_hint_id}">Up to 100 characters.</p>
    {name_error}
    ```

  - **The element that shows a reason is the site's.** Hermet puts no HTML of its own into a page's body: the site writes one small component (`FieldError` above) and every form of the site uses it, so the element, its classes and its CSS are the site's, scoped like any component's.
  - **IDs and `aria-describedby`.** The state gives the three IDs of a field: `state.field_id("name")` for the field itself (`name`), `state.hint_id("name")` for its hint (`name-hint`) and `state.error_id("name")` for its reason (`name-error`). In a form that has a name they start with it (`contact-name`, `contact-name-hint`, `contact-name-error`), and a template that takes all three from the state never has an ID twice.
    - The form's name comes from the type, `#[form(id = "contact")]`: enough for two different forms on one page with a field of the same name.
    - **The same form twice on one page** (a sign-up form at the top and at the foot) has one type, so each place gives its own name: `SignupInput::blank().with_id("signup-top")` for the empty form, and `state.with_id("signup-top")` on the state shown again (the handler knows which place sent it from a hidden field, or each place posts to its own path). `with_id` keeps lowercase letters, digits and `-`.
    - `state.described_by_hint("name")` gives the value of `aria-describedby`: the hint's ID and, only when the field has a reason, the reason's ID after it. A field never names an element that is not on the page, and a screen reader reads the hint and then the reason. `state.described_by("name", ids)` is the same with IDs of the site's own in place of the hint's (`""` for a field with nothing under it).
  - **A password is not shown again: `secret`.** The state keeps what was sent so that the form can show it, and a view copies `state.value(…)` into the field. For a password that would put it into the HTML of the 422 answer when any field is refused. A field marked `secret` is left out of the state: `state.value("password")` is empty whatever was sent, and its reason is still shown under it. Write a password as `#[field(required, raw, secret)]` (`raw`: read as sent, spaces included):

    ```rust
    #[derive(hermet::FormInput)]
    pub struct SignupInput {
        #[field(required, email)]
        email: String,
        #[field(required, raw, secret, min = 12)]
        password: String,
    }
    ```

    ```html
    <input id="{password_id}" name="password" type="password" required minlength="12" aria-invalid="{password_invalid}" aria-describedby="{password_described_by}">
    {password_error}
    ```

    The password's `<input>` has no `value` in the template at all, which is the first line of defence; `secret` covers a view that fills every field the same way, and `form.state::<T>()` in a handler's own check.
  - **A check that needs the database or the session stays in the handler**, and adds its reason to the same state: `state.refuse("name", "This name is taken.")`. For an input that met every declared rule, `form.state::<T>()` is the state with the values as sent and no reason yet. A reason about the whole form is kept under a name that is no field (`state.refuse("form", …)`, read with `state.message("form")`) and shown above the fields. `state.is_refused()` says whether there is any reason.
  - **The wording** is Hermet's, in English (`Reason::text()`: "This field is required.", "Too long: at most 100 characters."), unless the site gives its own: `state.worded(|field, reason| …)` takes one function for the whole site, which returns the text for a field and a `Reason` (`Reason::Missing`, `Reason::TooLong { max }`, …) or `None` to keep Hermet's. `Reason` is `#[non_exhaustive]`: the function needs a `_ =>` arm.
  - The `maxlength` and `required` of the HTML are written by the site, beside the rules: nothing compares the two (`examples/min-form` has a test that does). The JSON body of `Api::post` is not read this way: it is `serde`'s.
  - No crate is added to the site's Wasm for this. `examples/min-form` (a hint and a reason under each field), `examples/contact` (a named form) and the knowledge base's posting form (the site's own check of the tags, and a reason about the whole form) use it.
- **Only some member types.** `Form::at(…)` takes the same `.only_for([…])` as a page, and an API has the member types on its path (`Api::post(only_for([EDITOR], "/api/approve"), …)`, and `Api::get` in the same way), as they also decide what its handler receives. The Gate decides right after the Origin check, before it looks at the body's size or type or at the query, and the handler is not called for anyone else. Another member type gets 403 (logged with the member type). A guest who sends a form is sent to the login page with a 303, `?next=` being the page the form was sent from (its Referer, when that is this site; otherwise `/`): this also covers a session that ended between opening the page and sending, and a Client Island that falls back to submitting the form. What was typed is not kept. On a site without `App::guest_redirect`, and for an API, a guest gets 401. Without `only_for` or `cloudflare_access` (and, for an API, `logged_in`), the handler is called for everyone, guests included, and the session is an `Option` it decides on. An `only_for` that can let no one in (no `App::sessions`, an empty list, or member types that are not in `Sessions::members`) answers 500 with the reason in the log, on a page, a form or an API alike (2026-11-28; before, a form could only refuse inside its handler, and with no 403 it answered 404).
  ```rust
  .page(Page::at("/review", pages::review::page()).until_deploy().only_for([EDITOR]))
  .form(Form::at("/review/approve", api::review::approve).only_for([EDITOR]))
  .form(Form::at("/review/reject", api::review::reject).only_for([EDITOR]))
  ```
- A Client Island that submits without reloading can fall back to submitting the form when the API rejects it (guests then go to the login page), which gives the same flow as without JS (see `buy.html` in `examples/shop`).
- As with forms, the Gate checks Origin and more first (see above). This entry point may change state.

**GET API (`Api::get`) with a path alone: JSON, for reading**

```rust
// Manifest
.api(Api::get("/api/favorites", api::favorites::list))

// GET /api/favorites?slug=kenpo → {"slug":"kenpo","nums":["7"]}
pub async fn list(ctx: context::ApiGet) -> Result<Favorites, Reject> {
    let slug = ctx.query().get("slug").ok_or(Reject::BadRequest)?;
    let s = ctx.session().ok_or(Reject::Login)?;  // guests get 401
    Ok(Favorites { slug: slug.to_string(), nums: nums(ctx.bindings(), &s.user.id, slug).await? })
}
```

- `ctx: context::ApiGet` (`use hermet::context;`) has `session()` (`None` for a guest), `query()`, `bindings()`, `shared()` and `cookie(name)`.
- **What the type rules out**: starting or ending a session, purging the cache, and sending an email or a message to a queue. **What it does not rule out**: writing to the site's data through `bindings()` (D1, KV and the rest). A GET API is meant for reading, and keeping it so is up to the site (see the note on GET below).

- The returned value is serialized to JSON. The response always carries `Cache-Control: private, no-store`, `X-Content-Type-Options: nosniff`, and `Content-Type: application/json` (rejections are also `private, no-store`).
- An `Option` that is `None` is the JSON value `null`, with 200. For a 404, return `Err(Reject::NotFound)`.
- It runs only in the Gate and never goes through the Shared Renderer entrypoint, so it is not cached. A read right after a change returns the new value.
- Like POST, it can be called only from the same origin. Requests with `Sec-Fetch-Site` of `same-origin` or `none` (opened from the address bar) pass; everything else (including `same-site`) gets 403. No CORS headers are sent.
- The path must be fixed. Values arrive in the query (`ctx.query()`). A malformed query gets 400.
- A GET can be triggered by a link, a prefetch, or a browser retry. **Recording a view is fine in a GET. Operations that require the user's intent, such as purchases, contract changes, or granting permissions, belong in a form or `Api::post`.** The handler returns only a value, so it cannot set cookies. Its context has no session operations and no purge, as a Server Island's has none (Server Islands also run on every GET, so the same rule applies).
- One path can have one GET API and one POST API. A POST to a path with only a GET API gets 405 (`Allow: GET, HEAD`). HEAD is answered with the same checks and headers and no body.

<a id="api-get-kinds"></a>**GET API: who gets the answer (`shared`, `bundled`, `logged_in`, `only_for`, `cloudflare_access`)**

With a path alone, `Api::get` answers JSON to whoever asks and never caches it. A text or a file is a GET API too, with who gets it written on its path:

| Path | Who gets it | Cached | The handler's `ctx` | It returns |
|---|---|---|---|---|
| `"/api/favorites"` | Whoever asks, a guest included | Never | `context::ApiGet`: `session()` is an `Option<&Session>` | A value, sent as JSON |
| `logged_in("/my/posts.csv")` | A logged-in user; a guest gets 401 | Never | `context::LoggedInApiGet`: `session()` is a `&Session` | `Text` or `File` |
| `only_for([READER], "/audio/{id}")` | These member types; a guest gets 401, another member type 403 | Never | The same | `Text` or `File` |
| `cloudflare_access(STAFF, "/orders.csv")` | A person [Cloudflare Access](#pages-forms-and-apis-for-people-let-in-by-cloudflare-access) let in; anyone else gets 403 | Never | `context::AccessApiGet`: `identity()`, and no `session()` | `Text` or `File` |
| `shared("/sitemap.xml")` | Everyone, the same answer | `.cache(…)`, required | `context::SharedApiGet`: `params()` and `shared()` | `Text` or `File` |
| `bundled("/robots.txt")` | Everyone, from what is in the Worker alone | `.cache(…)` or `.until_deploy()`, required | `context::BundledApiGet`: `params()` | `Text` |

- `shared` and `bundled` are the functions that write [the kind of a page](#pages) on its path. All five are in `hermet` (`use hermet::{bundled, cloudflare_access, only_for, shared, logged_in};`), and take a path with `{name}` parts. A closure needs no type for its `ctx`.
- **What is cached cannot hold one user's data**: the context at `shared(…)` and `bundled(…)` has no session, cookie, query or `bindings()`, and what is at `logged_in(…)`, `only_for(…)` and `cloudflare_access(…)` has no `.cache(…)`. Both are compile errors.
- **JSON with a kind on the path is written out**: `Text::json(&value)?`. Returning the value itself does not compile there: a `String` meant for `robots.txt` would otherwise go out as a JSON string.
- **`None` is a 404 for a text and a file, and `null` for JSON:**

  | The handler returns | With a path alone | With a kind on the path |
  |---|---|---|
  | `Ok(None)` of a value (`Option<Favorite>`) | 200, `null` | (does not compile) |
  | `Ok(None)` of an `Option<Text>` | (does not compile) | 404 |
  | `Ok(None)` of an `Option<File>` | (does not compile) | 404 |

  "There is no value" is an answer for an API that its own page reads; a text or a file that is not there has no body to send. A closure whose every answer is `Ok(None)` has to say which it would have been, `Ok(None::<Text>)` or `Ok(None::<File>)`. Without it the compiler stops with `type annotations needed` and proposes arguments for `Api::get::<…>`: write the type at the `None` in place of them. (At `bundled(…)` there is only `Text`, and `Ok(None)` is enough.)

**Public text (`robots.txt`, `sitemap.xml`, RSS, public JSON)**

```rust
// Manifest
.api(Api::get(bundled("/robots.txt"), feeds::robots).until_deploy())
.api(Api::get(shared("/sitemap.xml"), feeds::sitemap).cache(Cache::Ttl(3600)).tags(|_| vec!["laws".to_string()]))

pub async fn sitemap(ctx: context::SharedApiGet) -> Result<Text> {
    let laws = laws::all(ctx.shared()).await?;
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n");
    // … append values through escape_text (element content) or escape_attr (attribute values) …
    xml.push_str("</urlset>\n");
    Ok(Text::xml(xml))  // or an Option<Text>: Ok(None) is a 404
}
```

- This entry point returns only text that is the same for everyone. As with pages, the Gate requests it from the Shared Renderer entrypoint and that response is cached. You must choose `.cache(…)` or `.until_deploy()` (`.until_deploy()` only at `bundled(…)`, whose handler has no `shared()`). Entries can be purged with `.tags(…)` and `Purge`.
- The handler receives only the shared data and the path parameters: no session, cookies, query, headers, or host. (Using the host could leave URLs for someone else's host in the cache.) The site's own URL for the sitemap is a constant in your code.
- The only kinds you can return are `Text::plain`, `Text::xml`, `Text::rss`, `Text::atom`, and `Text::json`. HTML, CSS, SVG, JS, `text/xml`, and `application/xhtml+xml` cannot be returned.
- Hermet sets the headers; site code cannot. Every kind gets `Content-Security-Policy: default-src 'none'; sandbox` and `X-Content-Type-Options: nosniff`, so a `<script>` inside XML does not run when the XML is opened directly in a browser (RSS readers and crawlers ignore the CSP, so they are unaffected). Browsers get `Cache-Control: no-cache`; caching happens in Workers Cache, in front of the Shared Renderer entrypoint.
- The query is ignored (`/sitemap.xml?x=1` returns the same content). POST and other methods get 405 (`Allow: GET, HEAD`). Unlike a GET API with a path alone, any site may ask for it.
- Adding a public text route with a `{param}`, such as `/docs/{slug}`, does not hide a page at a fixed path such as `/docs/search` (see the matching rule under [Pages](#pages)). The body is streamed through from the Shared Renderer entrypoint, so even a large sitemap is not buffered.

**Public files (shared audio and the like)**

```rust
// Manifest
App::new(hermet::generated!()).shared_r2("AUDIO", "shared/")   // the R2 location (bucket and key prefix) that public entry points may read
.api(Api::get(shared("/audio-shared/{slug}/{num}"), api::audio::shared).cache(Cache::Ttl(86400)).tags(law_tags))

pub async fn shared(ctx: context::SharedApiGet) -> Result<Option<File>> {
    // … check that the target exists; otherwise Ok(None) (404) …
    Ok(Some(File::r2(FileKind::Mpeg, "AUDIO", &format!("shared/{slug}/{num}.mp3"))))
}
```

- As with public text, the Gate requests it from the Shared Renderer entrypoint and that response (the whole file) is cached. The handler receives only the shared data and the path parameters. You must choose `.cache(…)` (files live outside the deploy, so there is no `.until_deploy()`). Entries can be purged with `.tags(…)` and `Purge`.
- **Only locations declared with `App::shared_r2(bucket, key_prefix)` can be read from R2.** If the handler returns a key outside them, Hermet returns 500 without reading it (the reason is logged). So even if a handler forgets the key prefix, a members-only file cannot end up in the public cache. Keep members-only files outside the declared locations. A prefix of `""` means the whole bucket (a public-only bucket). The prefix is compared as a plain string from the start, so to separate by folder, end it with `/` (`"shared"` would also match `shared-old/…` and `sharedx`).
- Range requests are honored (206 with `Content-Range`; 416 when out of range). The cache does the slicing; the Shared Renderer entrypoint reads the whole file once. Multiple ranges, and a Range with `If-Range`, get the whole file with 200. HEAD ignores Range and reports the full size. When the cache is not in the path (local `wrangler dev`), the Gate does the slicing.
- Browsers get `Cache-Control: public, max-age=` set to the shorter of the **remaining lifetime** of the cache entry in Workers Cache and one hour. A browser never keeps a stale file past that entry's expiry. **Purge affects only Workers Cache.** A file the browser has already received is used until its own expiry (at most one hour). For a file that must be replaced immediately, change its key and URL.
- Hermet sets the headers: the type from the `FileKind` allowlist, `Content-Security-Policy: default-src 'none'; sandbox`, `X-Content-Type-Options: nosniff`, and `Accept-Ranges: bytes`. Cookies are neither read nor set. Pages on other sites can fetch the file (it may be played in someone else's `<audio>`).
- A 404 for a missing target is cached for `.not_found_ttl(seconds)` (60 seconds by default).

**Per-user texts and files (audio, exports)**

```rust
// Manifest
.api(Api::get(only_for([READER], "/audio/{slug}/{num}"), api::audio::article))
.api(Api::get(logged_in("/my/posts.csv"), api::posts::csv).limit(Limit::brake(BRAKE).per_client()))

pub async fn article(ctx: context::LoggedInApiGet) -> Result<Option<File>, Reject> {
    let (slug, num) = (ctx.params().require("slug")?, ctx.params().require("num")?);
    // … check that the target exists …
    Ok(Some(File::r2(FileKind::Mpeg, "AUDIO", &format!("{slug}/{num}.mp3"))))   // R2 bucket (binding) and key
}
```

- `ctx: context::LoggedInApiGet` has `session()` (a `&Session`), `params()`, `query()`, `bindings()`, `shared()` and `cookie(name)`, and as `context::ApiGet` no session operations, purge, email or queue.
- It runs only in the Gate and is never cached. Responses, including rejections, carry `Cache-Control: private, no-store`, `X-Content-Type-Options: nosniff`, and `Content-Security-Policy: default-src 'none'; sandbox`.
- **Login is required.** Without a session, Hermet returns 401 without calling the handler. `only_for([…], path)` narrows access further to certain member types; at `logged_in(path)` any logged-in user is allowed.
- **The session and the member type are checked on every Range request.** The playback URL does not change. A logout or a revoked permission takes effect from the next Range request (what the browser has already fetched keeps playing locally). Guests get 401 and disallowed member types get 403; there is no redirect to the login page (an `<audio>` element could not come back from it).
- **The order of the checks** is that of a GET API with a path alone: the same origin (403), who may ask (401, 403), the query (a malformed one is a 400), the limits of `.limit(…)` (429), then the handler. A HEAD and a Range request each count as a request.
- For a file, Range requests are honored (206 with `Content-Range`; 416 when out of range). Without Range, the response is 200 with the whole file. HEAD ignores Range and returns 200 with the full `Content-Length` (HTTP defines Range handling only for GET). A Range with `If-Range` is not honored; the whole file is returned with 200 (no ETag is issued yet). R2 files are streamed without being loaded into Wasm memory, with `Content-Length` set. R2 is read once per Range request (the range and the size come from the same read, so replacing the file mid-stream cannot mix a range with content from a different version). Only when the range falls outside the file is there a second read, to learn the size. A `Text` is always sent whole.
- Same origin only (as with a path alone). A page on another site gets 403 even with cookies.
- A `File` is `File::r2(kind, bucket, key)` or `File::bytes(kind, bytes)`. A `Text` is one of the kinds above, such as `Text::json(&value)?`. `.download_as("name.csv")` makes it a file to save (`Content-Disposition: attachment`). Audio and images are `inline` by default; everything else is `attachment`.
- The only kinds of file you can return are those on the `FileKind` allowlist (mp3, ogg, wav, png, jpeg, webp, pdf, csv, json, zip, xlsx, docx, octet-stream). The list may get more kinds, so a `match` on `FileKind` in your site needs a `_ =>` arm. HTML, CSS, SVG, JS, and XML cannot be returned.
- Failures are status codes only (`<audio>` cannot tell 404 from 403). To show a reason on the page, check first with a POST API.
- A page that plays audio declares `media = ["self"]` in Cargo.toml (see [Audio and video](#audio-and-video)).

**Cache purge (`ctx.purge`)**

Forms, `Api::post`, webhooks, program APIs and queue consumers purge with `ctx.purge`. A scheduled job uses `ctx.purge_later` ([Scheduled jobs and the purge queue](#scheduled-jobs-and-the-purge-queue)). GET entry points (Server Islands, `Api::get`, a WebSocket route's function) have no purge.

- `ctx.purge` accepts `Purge::Page` (the page at that URL, including equivalent URL spellings), `Purge::Tag`, `Purge::Prefix` (starts with `/`, no `?` or `#`), and `Purge::Everything`. Each target is sent once: targets that name the same page or tag (`/products/1` and `/products/1/`, a path written with its characters and with their `%xx`), or the same prefix, are taken once before they are split into calls, so a URL named twice is never sent twice. If more than 100 remain, Hermet sends them in batches of 100. The result is a `PurgeOutcome` (`Done`, `Queued`, `RateLimited`, `Skipped`). Purge is limited to 5 calls per minute (with a burst allowance of 25), and being rate-limited does not fail the handler. A purge can also take from a few seconds to over ten seconds to reach every data center. So that pages with any path or tag can be purged, Hermet hashes the path, and also hashes tags that are not valid as written (the same transformation when tagging and when purging).
- Cloudflare and `hermet dev` compare Cache-Tag values without regard to ASCII case. Path and prefix matching remain case-sensitive. Hermet hashes site tags beginning with `h:`, `path:` or `hermet-` in any ASCII case. Use the original spelling to purge a hashed tag. Each call to `ctx.purge_later` queues a repeated target once. Separate calls may record later changes to the same target.
- `Purge::Page` clears both spellings of a path such as `/tags/a|b` and `/tags/a%7Cb`. The same applies to `[`, `]` and a literal `%` (one without two hex digits after it). Even if two fixed routes use these spellings for different pages, purging either clears both. They still have separate cache entries. This rule does not change redirects or `Purge::Prefix`.

### A form with a file (`Form::upload`)

A visitor sends a file with an ordinary HTML form, and the site stores it in R2. It needs no JavaScript, and the answer is a redirect, as for other forms. The manifest says which field has the file, which bucket gets it, and how large it may be.

```rust
// Manifest
.form(
    Form::upload("/photos", Upload::to(PHOTOS, "photo", BodyLimit::mib(10)), photos::add)
        .limit(Limit::brake(BRAKE).per_client()),
)

pub async fn add(ctx: context::Form, form: FormData, file: SentFile) -> Result<Redirect, Reject> {
    let caption = form.get("caption").ok_or(Reject::BadRequest)?;        // the fields are here before the file is read
    let file = match file {
        SentFile::File(file) => file,
        SentFile::Nothing => return refused("Choose a photo."),          // Err(Reject::Invalid(…)): the page again
        SentFile::TooLarge => return refused("At most 10 MB."),
    };
    if !file.first_bytes().starts_with(b"\x89PNG\r\n\x1a\n") {
        return refused("The photo has to be a PNG file.");
    }
    let id = file.random_name()?;
    file.store(&format!("photos/{id}"), FileKind::Png).await?;           // the file goes to R2 now
    // … save the id and the caption in D1. If that fails and the answer is an Err, Hermet deletes the file …
    Ok(Redirect::to(LocalUrl::new("/thanks").ok_or(Reject::BadRequest)?))
}
```

```html
<form method="post" action="/photos" enctype="multipart/form-data">
  <input name="caption" required>
  <input type="file" name="photo" accept="image/png" required>
  <button>Upload</button>
</form>
```

- **The file field is the last field of the form.** The other fields, `{hermet:lang-field}` too, come before it, and a button after it has no `name`. R2 has to know the length of a file before its first byte, and a form does not give it. With the file last, it follows from the length of the whole request. A form with a field after the file gets 400, with the reason in the log, and nothing is stored. That holds for a form the handler refuses without storing its file as well, and the handler may have run by then. The exception is a file over twice the limit: Hermet does not read the rest of it, and the handler's answer is sent.
- **The file is not held in memory.** It goes to R2 as it arrives, when the handler calls `store`. If the visitor's connection breaks, R2 has nothing of it.
- **The checks come first.** The Origin, `.only_for(…)`, `cloudflare_access(…)` and `.limit(…)` work as on every form, before the body is read. The handler can refuse a field before the file is stored.
- **The limit is of the file**: from 1 KiB to 1 GiB. The other fields together have 64 KiB (413). For a file over the limit the handler gets `SentFile::TooLarge`. Cloudflare has a limit of its own for a request, [by the plan of the zone](https://developers.cloudflare.com/workers/platform/limits/#request-and-response-limits) (100 MB on Free and Pro), and answers a larger one itself.
- **When the form is refused, the visitor chooses the file again.** `Reject::Invalid` shows the page with the text that was typed, but a page cannot fill in a file field. Hermet reads the rest of a refused file, up to twice the limit, so that the browser is done sending when the answer arrives. A larger one is answered at once, and a browser may then show a connection error of its own in place of the page.
- **The browser is not trusted.** `sent_name()` and `sent_type()` are what the visitor's browser said. Show the name as text, and do not make a key from it. The type is not stored: `store(key, kind)` takes a `FileKind`, which has no HTML, SVG or JavaScript. `first_bytes()` (512 bytes) tells kinds of file apart, but does not prove that the rest is sound.
- **Every file has a new key.** `store` does not replace an object: a key that is in use is a 500, and the object stays as it was. `random_name()` gives 32 characters from 128 random bits. To replace a file, store the new one, change the row that names it, and then delete the old object.
- **What a later step leaves.** If the handler answers `Err(…)` after `store`, Hermet deletes the object. An object can still be left without its row, when the Worker is stopped between the two or the deletion fails (that is in the log).
- **An upload is not public.** R2 keeps it, and the site decides who gets it: a `File` of an [`Api::get`](#api-get-kinds) for a logged-in user, or one at `shared(…)`, which needs the location declared with `App::shared_r2`. To show a photo at several widths, see [Images at several widths](#images-at-several-widths-app-images). Hermet sends a `File` with `nosniff` and a CSP that runs nothing.
- `hermet dev` does the same with its local R2, the limit and a refused upload included. It has no limit of Cloudflare's for the size of a request.
- **Not supported**: several files in one form, and a request without `Content-Length` (411; browsers send one with a form).

[`examples/upload`](examples/upload/README.md) is a photo wall: PNG, JPEG and WebP, with a caption in D1.

### Sending email

A site sends email through Cloudflare Email Service: a contact form that notifies the owner, a confirmation after a sign-up, a report from a scheduled job. To receive email, see [Receiving email](#receiving-email).

```rust
// cloudflare.rs
pub const MAIL: Email = Email::binding("MAIL");

Worker::new("my-site")
    .compatibility_date("2026-11-13")
    // Nothing is required. The three restrictions are optional; Cloudflare refuses a message outside them
    .env(MAIL, bindings::send_email().destination_address("owner@example.com").allowed_sender_addresses(["contact@example.com"]))
```

```rust
// A form's handler (hermet::bindings!() gives bindings::MAIL)
use worker::SendEmailBuilder;

pub async fn receive(ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
    let message = /* … checked input … */;
    let email = SendEmailBuilder::builder("contact@example.com", "owner@example.com", "New message from the contact form").text(&message).build();
    ctx.email(bindings::MAIL)?.send_with_builder(&email).await.map_err(|e| Reject::Internal(worker::Error::RustError(format!("the email was not sent: {e:?}"))))?;
    Ok(Redirect::to(LocalUrl::new("/thanks").ok_or(Reject::BadRequest)?))
}
```

- **`ctx.email(MAIL)?` returns the workers-rs `SendEmail`.** The message is built and sent with the workers-rs types as they are (`SendEmailBuilder::builder(from, to, subject)`, then `.text(…)`, `.html(…)`, `.reply_to(…)`, `.cc(…)`, `.bcc(…)`, attachments and custom headers); Hermet adds no message type of its own. `send_with_builder` answers the message ID.
- **Where a site can send: forms, `Api::post`, webhooks, program APIs, scheduled jobs, a queue's consumers and the handler of incoming email** (`ctx.email` in each). Pages, Server Islands and `Api::get` cannot: what they receive has no `email`. A cached page is rendered once and served many times, and a GET arrives when someone merely follows a link.
- **Restrict the binding.** Cloudflare enforces the restrictions you set on the binding, whatever the site's code does. For a form that notifies one inbox, set `destination_address` to that address. For several recipients, use `allowed_destination_addresses`. Setting both a single recipient and a nonempty recipient list stops the build. Use `allowed_sender_addresses` to restrict senders. Each entry must be a single bare address (`name@example.com`). Empty strings and placeholders stop the build.
- **An empty list adds no restriction.** Hermet omits `allowed_destination_addresses` or `allowed_sender_addresses` from the binding configuration when that list is empty. Other restrictions still apply. If your site requires a list, check that it has at least one address in `cloudflare.rs` before passing it to the binding.
- **Keep what a visitor writes out of the addresses and the subject.** Cloudflare refuses a line break in an address (`E_VALIDATION_ERROR`). It keeps a line break in a subject inside the subject, so a subject cannot add a header; Hermet does not refuse or change it. With the recipient, the sender and the subject the site's own, a visitor's text reaches the body only.
- **A refused message is an error with Cloudflare's `code`**, read with `worker::js_sys::Reflect::get(&error, &"code".into())`. The ones a site is likely to meet: `E_VALIDATION_ERROR` (an address that is not one, neither text nor html), `E_RECIPIENT_NOT_ALLOWED` (outside the binding's restrictions, or not a verified address while no sending domain is onboarded), `E_RECIPIENT_PLAN_RESTRICTED` (not a verified destination address, on a plan that sends to those only), `E_SENDER_NOT_VERIFIED` (outside `allowed_sender_addresses`), `E_SENDER_DOMAIN_NOT_AVAILABLE` (the sender's domain is not the account's, or not onboarded), `E_RATE_LIMIT_EXCEEDED` and `E_DAILY_LIMIT_EXCEEDED`. A message with no recipient at all is a `TypeError` without a code.
- **A public form that sends email needs a limit of its own**, or anyone can fill the inbox and use up the account's allowance. `examples/contact` holds 20 emails an hour with `ctx.limit_exact`, which counts in D1 and answers 429 with `Retry-After` at the limit. In front of it, a brake at the form's entrance cuts a flood before D1 is asked (see [Limiting requests](#limiting-requests)).
- **What the owner sets up at Cloudflare** (dashboard, Email Service): verify the destination address the site sends to; onboard the sender's domain for Email Sending, which adds DNS records to the zone (MX and SPF on a `cf-bounce` name, a DKIM record, and a `_dmarc` record if the zone has none). On Workers Free a site sends to verified destination addresses only; Workers Paid sends to any recipient. `hermet deploy` uploads the binding and does not check any of this: a missing piece shows as one of the codes above at the first send.
- **Locally nothing is sent**: `hermet dev` keeps each message as a file (see [`hermet dev`](#development-workflow-with-or-without-wrangler)).

### Receiving email

Email to an address of a domain on Cloudflare can go to the site: an inbox that stores what arrives, a ticket opened by an email, a reply that becomes a comment. Cloudflare's Email Routing takes the message and hands it to the Worker, and one handler of the site decides what becomes of it.

```rust
// src/manifest.rs
app.incoming_email(inbox::receive)
```

```rust
// src/lib.rs, beside the Gate and the Shared Renderer: Cloudflare hands each message here
#[event(email)]
async fn email(message: ForwardableEmailMessage, env: Env, ctx: Context) -> Result<()> {
    hermet::incoming_email(hermet::cached_app!(manifest::app), message, env, ctx).await
}
```

```rust
// src/inbox.rs
use worker::{FixedLengthStream, ForwardableEmailMessage};

pub async fn receive(ctx: context::IncomingEmail, message: ForwardableEmailMessage) -> Result<(), Retry> {
    if !message.to().eq_ignore_ascii_case("inbox@example.com") {
        message.set_reject("There is no such address here");   // for good: the sender is told
        return Ok(());
    }
    let id = /* … the row of this message in D1, the same one when it arrives again (examples/inbox) … */;
    // The message goes to R2 as it arrives: the Worker never holds the whole of it
    let raw = FixedLengthStream::wrap(message.raw_byte_stream(), message.raw_size() as u64);
    ctx.bindings().r2(bindings::MAIL)?.put(format!("messages/{id}.eml"), raw).execute().await?;
    ctx.queue(bindings::ARRIVED)?.send(&Stored { id }).await?;   // the slow part runs in a consumer
    Ok(())
}
```

- **What the handler returns is the answer to the sender's server.**

  | The handler | The sender's server gets |
  |---|---|
  | `Ok(())` | Accepted |
  | `Err(Retry)`: a `?`, or `Retry::because("…")` | A temporary failure. That server decides whether and when it sends the message again. The reason goes to the log only |
  | `message.set_reject("…")`, then `Ok(())` | Rejected for good, with your reason |

  A panic is a failure too. The log names no address and no subject.
- **The same message can arrive more than once**, also after it was accepted: Cloudflare runs the handler once for each recipient, and a failure for one can bring the message again for all. Write the handler so that a second run does no harm. `examples/inbox` makes a row in D1 first, unique by recipient, sender and `Message-ID`, and names the object in R2 after the row, so a second run writes the same things again or has nothing left to do. A message without a `Message-ID` cannot be told from another one, and is a new row each time. Do not compare the bytes: servers on the way add headers, so they differ from one delivery to the next.
- **Anyone can write any sender on an email.** Take `from()`, the headers and the body as input, not as proof of who sent it. This is why `context::IncomingEmail` has no session and cannot end a user's sessions (`revoke_user`), which a webhook's handler can. It has `bindings()`, `shared()`, `limit()`, `limit_exact()`, `purge()`, `email()`, `queue()`, `ai()` and `room()`, and like every handler it cannot reach the session KV and the secrets Hermet keeps.
- **One handler for every address.** Which addresses bring email to the Worker is set at Cloudflare; `message.to()` says which of them this message came to, with what follows a `+` in it. Compare it without regard to upper and lower case. A second `App::incoming_email` stops at startup.
- **The message is the type of workers-rs as it is**: `from()` and `to()` (the addresses the servers used, which the headers do not have to match), `headers()` (`worker::Headers(message.headers()).get("subject")?`), `raw_size()`, and the whole message as `raw_byte_stream()` or `raw_bytes()`, once. Hermet does not read the text or the attachments out of it: use a MIME crate, best in a consumer.
- **`forward` and `reply` are Cloudflare's**: `message.forward("owner@example.com").await?` goes to a verified destination address only. `message.reply(&answer).await?` takes a `worker::EmailMessage` that holds a whole message as text, once for each message that arrives, to its sender and from the domain it came to. A `reply` that fails counts as that one reply, so a second try is refused, and a message with more than 100 entries in its `References` header cannot be answered. An answer needs no binding.
- **Size and time.** Cloudflare takes messages of up to 25 MiB, so Hermet has no limit of its own; to refuse a large one, look at `raw_size()` and call `set_reject`. Keep the handler short: store the message, and do the rest in a [queue](#queues-background-jobs-and-retries)'s consumer. A queue's message holds 128 KB, so send the number or the key of what was stored.
- **An address anyone can write to needs a limit of its own.** `ctx.limit(BRAKE, &message.from()).await?` makes a message over the limit a temporary failure. The sender's address can be made up, so this slows down one careless sender, not a determined one.
- **What the owner sets up at Cloudflare**: turn on Email Routing for the domain, and add a routing rule for the address with the action "Send to a Worker" (or the catch-all). `hermet deploy` does not read or change those rules; for a Worker with a handler, its result reminds you of them. A rule names the Worker, so look at it again after renaming the Worker.
- **Not in Hermet yet**: an address on `workers.dev`, which is a beta at Cloudflare and has no setting in `cloudflare.rs`.
- **Locally**, `hermet dev email message.eml --from visitor@example.org --to inbox@example.com` hands a message to the handler of a running `hermet dev` and says what became of it: see [`hermet dev`](#development-workflow-with-or-without-wrangler).
- Checked with real email once, on 2026-12-30: a small message to an address of a domain, on a deployed site that keeps the text in D1. A second delivery, the failures, a rejection, `forward`, `reply` and storing the message in R2 were run with `hermet dev` only.

### Queues (background jobs and retries)

A site hands work to Cloudflare Queues: a form answers at once and the slow part runs afterwards, a webhook is acknowledged and then processed, a scheduled job splits its work into pieces. Cloudflare delivers each message to a consumer in the same Worker, and delivers it again when the consumer fails.

```rust
// cloudflare.rs
/// The binding the site sends with
pub const JOBS: Queue = Queue::binding("JOBS");
/// The site's name for a queue it receives from
pub const NOTIFY: Consumer = Consumer::named("NOTIFY");

Worker::new("my-site")
    .compatibility_date("2026-11-13")
    .env(JOBS, bindings::queue().name("my-site-jobs"))
    .triggers([triggers::queue(NOTIFY).name("my-site-jobs").max_retries(3).dead_letter_queue("my-site-jobs-dead")])
```

```rust
// src/lib.rs: gives bindings::JOBS and bindings::NOTIFY, and says what the queue JOBS sends to carries
pub mod bindings {
    hermet::bindings! {
        JOBS: Queue<crate::jobs::Notify>,
    }
}

// src/manifest.rs
App::new(hermet::generated!())
    .form(Form::at("/posts", posts::publish))
    .consumer(bindings::NOTIFY, jobs::notify)

// The message: any type that is serde::Serialize and serde::Deserialize
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Notify {
    pub post_id: u32,
}

// A form's handler sends, and answers without waiting for the work
pub async fn publish(ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
    let post_id = /* … save the post … */;
    ctx.queue(bindings::JOBS)?.send(&Notify { post_id }).await?;
    Ok(Redirect::to(LocalUrl::new("/posts").ok_or(Reject::BadRequest)?))
}

// The consumer: called once per message
pub async fn notify(ctx: context::Queue, job: Notify) -> Result<(), Retry> {
    let db = ctx.bindings().d1(bindings::DB)?;
    /* … the work for job.post_id … */
    Ok(())
}

// src/lib.rs: Cloudflare hands each batch here
#[event(queue)]
async fn queue(batch: hermet::QueueBatch, env: Env, ctx: Context) -> Result<()> {
    hermet::queue(hermet::cached_app!(manifest::app), batch, env, ctx).await
}
```

- **The binding and the consumer are two things.** `JOBS` (a `Queue`) is a binding: the site sends with it. `NOTIFY` (a `Consumer`) is the site's name for a queue it receives from. It is not a binding: a site that only receives from a queue has no `Queue`, and Cloudflare tells a batch's queue by the queue's name. Both are declared in `cloudflare.rs` and reach the code as typed constants (`hermet::bindings!`). A queue's name at Cloudflare may differ per mode (`my-site-jobs`, `my-site-jobs-dev`); the constants do not, so the manifest is the same in every mode, and every mode declares the same consumers (`config.bindings_differ`).
- **The site says once which type a queue carries, and both ends are checked against it.** `cloudflare.rs` does not know the site's types, so the type is written in `hermet::bindings!`. The build knows which consumer receives from the queue a binding sends to, so `JOBS: Queue<crate::jobs::Notify>` makes `bindings::JOBS` a `hermet::Queue<Notify>` and `bindings::NOTIFY` a `hermet::Consumer<Notify>`. Sending another type, or registering a consumer that takes another type, does not compile. Neither does a queue whose type is not said: the compiler shows the line to write.
  - **A queue the site only receives from is named by its consumer**: `NOTIFY: Consumer<crate::jobs::Notify>`. What another Worker sends there cannot be checked. A queue the site only sends to is named by its binding, as above. When two bindings send to one queue, the first in name order says the type for both.
  - **A dead letter queue has a type of its own** (`GIVEN_UP: Consumer<crate::jobs::Notify>` in the example of a second consumer on `my-site-jobs-dead`). It is not taken from the queue whose messages end there, because several queues can share one, and because a message that did not fit the first consumer's type ends there too. To look at those as well, take `serde_json::Value`.
  - **For several kinds of message in one queue, use an `enum`** as its type.
  - **Which queue a name stands for is read from the mode being built.** If `JOBS` and `NOTIFY` are one queue in one mode and two in another, write the type of both. Written for both where they are one queue, the two must agree.
  - **Messages already in the queue are not checked.** When a deploy changes the type, those sent before it are read as the new type, also when they are delivered again later. A field that is added needs `#[serde(default)]`, and one that is renamed `#[serde(alias = "…")]`, until the older messages are gone; a message that does not fit is retried and ends in the dead letter queue.
- **`ctx.queue(JOBS)?` returns a `hermet::QueueSender<Notify>`.** `send(&message)` sends one message as JSON, which is what the consumer's argument is read from; `send_batch(messages)` sends several at once. Both also take the workers-rs builders (`worker::MessageBuilder`, `worker::BatchMessageBuilder`), and the type is checked there too. The message is your own type: `serde::Serialize` to send it, `serde::Deserialize` to receive it. Cloudflare's limits apply: 128 KB a message, 100 messages and 256 KB a batch.
  - **JSON is the one form a consumer reads.** `send` and `send_batch` send JSON, and that is what `App::consumer` decodes and what `hermet dev` delivers as Cloudflare does. Leave a builder's `content_type` as it is. `ctx.queue(JOBS)?.untyped()` is the workers-rs `Queue`, with nothing checked: for its `metrics()`, and for `send_raw` and `send_raw_batch`, which take a JavaScript value and can send it serialized with v8 (`QueueContentType::V8`), for values JSON cannot carry; that is outside what Hermet handles. A consumer reads the body through `JSON.stringify`, so a `Uint8Array` arrives as an object of indexes (`{"0":…}`), a `Map` or a `Set` as `{}`, and a `BigInt` is not read at all (the message is retried, and ends in the dead letter queue). `hermet dev` refuses a v8 message when it is sent.
- **Where a site can send: forms, `Api::post`, webhooks, program APIs, scheduled jobs, consumers and the handler of incoming email** (`ctx.queue` in each). Pages, Server Islands and `Api::get` cannot: what they receive has no `queue`, so sending there does not compile (`scripts/check-get-deps.mjs`). A cached page is rendered once and served many times, and a GET arrives when someone merely follows a link.
- **A consumer is a function, called once per message**, with the message read as the queue's type, its second argument. `App::consumer` takes a function, or a closure that captures nothing; what a consumer works with comes from its first argument, `context::Queue`. `hermet::queue` calls the consumers of the manifest it is given, and no other. `Ok(())` finishes the message. `Err(Retry)` has Cloudflare deliver it again: `?` makes a `Retry` from an error of a binding (`worker::Error`) and from a `Reject`, and `Retry::because("…")` carries the site's own reason. The reason goes to the log, with the message's ID and the number of the delivery. Hermet answers Cloudflare for each message on its own, so one failing message does not have the others of its batch delivered again. By default (`App::consumer`), the messages of a batch are handled one after another, in order. For independent messages whose async I/O can safely overlap and finish out of order, opt in with `App::consumer_concurrent(bindings::NOTIFY, 6, jobs::notify)` (Cloudflare Workers allows at most 6 concurrent open subrequests per invocation, so 6 — or fewer if a handler makes multiple concurrent subrequests — is the practical upper bound).
- **A message that cannot be read as the queue's type is retried too** (one sent before the type changed, or sent by another Worker), and so ends in the dead letter queue, where it can be looked at. The log says where the JSON stopped fitting, without quoting the message.
- **`context::Queue`** has what a webhook's handler has (`bindings()`, `shared()`, `purge()`, `email()`, `ai()`, `revoke_user()`, and `queue()`, to pass the next step on). Nobody is logged in where a message is handled: there is no `Session` and no session control.
- **A message can be delivered more than once**, also after the consumer returned `Ok`: Cloudflare delivers at least once. Write the consumer so that running it twice for one message does no harm. A message that carries the ID of a row and sets that row's state is safe as it is; for other work, record the work's ID in the same D1 `batch` as the work, as for [webhooks](#webhooks).
- **Retries and the dead letter queue.** A message is delivered `max_retries` + 1 times at most (without the setting, Cloudflare retries 3 times). After that it moves to the consumer's `dead_letter_queue`, and is dropped when the consumer names none. A dead letter queue is a queue like any other: a second consumer can receive from it (`examples/queue` marks such jobs as given up). The settings are Cloudflare's, under its names: `max_batch_size` (1 to 100; 10 without it), `max_batch_timeout` (seconds, 0 to 60; 5 without it), `max_retries` (0 to 100) and `dead_letter_queue`.
- **A wait before a retry, and a limit on batches at once.** `retry_delay(seconds)` (0 to 86400, one day) has a message that failed wait before it is delivered again; without it, it comes again at once. A job that calls an outside service with a rate limit needs it: retried at once, it meets the same limit and uses up its retries. `max_concurrency(n)` (1 to 250) is the most **batches** of the queue the Worker handles at the same moment; without it, Cloudflare runs more of them as the backlog grows, up to its own maximum. `max_concurrency(1)` handles one batch at a time, for work that must not run in parallel or a service that takes few calls at once (this is separate from `App::consumer_concurrent`, which controls how many **messages within one batch** run at once; with the default `App::consumer`, messages inside each batch stay sequential, whereas `App::consumer_concurrent` with `concurrency > 1` runs multiple messages from the same batch at once even under `max_concurrency(1)`). Both are settings of the consumer, written on `triggers::queue(…)`.
  - **A wait before the first delivery** is not a setting of the consumer. For every message of a queue, it is a setting of the queue itself: set it where the queue is made (the Cloudflare dashboard, or `wrangler queues update <name> --delivery-delay-secs <seconds>`). For one message, give it with the send: `send(MessageBuilder::new(&job).delay_seconds(60).build())` (`worker::MessageBuilder`, which sends JSON as `send` does). Cloudflare takes up to one day.
  - **A deploy sets each consumer to what `cloudflare.rs` says**, these two included. A setting taken out of the file goes back to Cloudflare's default at the next deploy: the deploy replaces the consumer's settings rather than adding to them.
- **`hermet deploy` uses queues that are there and creates none.** Create each queue once, in the Cloudflare dashboard or with `wrangler queues create <name>`. A deploy reads the account's queues before it sends anything: a queue the mode sends to or receives from, or a dead letter queue, that is not there stops it, and so does a queue it receives from that has another consumer (a queue has one consumer, and another Worker's is not taken over). Then it attaches the Worker to the queues of `triggers::queue(…)`, or sets the consumer it has there to the declared settings: see [hermet deploy](#hermet-deploy).
- **To stop receiving from a queue, say so**: put `triggers::queue_detached("my-site-jobs")` in the place of its `triggers::queue(…)` (and take its `App::consumer` out of the manifest), and deploy. That deploy removes the Worker as the queue's consumer, before it sends the new Worker; the messages then wait in the queue. Taking `triggers::queue(…)` out without it stops the next deploy before anything is sent, with the name of the queue: the Worker is still the queue's consumer at Cloudflare, and a Worker without a consumer for a queue has every message of it retried, then moved to the dead letter queue or dropped. The deploy asks for one of the two lines and removes nothing by itself. The line can stay or go afterwards: where the Worker is not the queue's consumer, it does nothing, and the result says so.
  - Why a deploy does not remove what is merely absent from `cloudflare.rs`: a consumer carries the Worker's name and nothing about who attached it. One added in the Cloudflare dashboard or by another tool looks the same as one an earlier deploy attached, so absence is not taken as a reason to remove it.
- **Locally the queues are in memory, and delivered at once**: see [`hermet dev`](#development-workflow-with-or-without-wrangler). `hermet dev queue NOTIFY '{"post_id":7}'` puts a message in by hand.
- **`App::purge_queue` is something else**: a table in the site's D1 that holds cache purges for the scheduled job ([Scheduled jobs and the purge queue](#scheduled-jobs-and-the-purge-queue)). It does not use Cloudflare Queues.

### Workers AI (calling a model)

A site calls the models Cloudflare hosts: a summary of a post, a translation, an answer to a question, a text read aloud. The call goes through a binding, so the site has no API key to keep.

```rust
// cloudflare.rs
pub const AI: Ai = Ai::binding("AI");

Worker::new("my-site")
    .compatibility_date("2026-11-13")
    .env(AI, bindings::ai())
```

```rust
// A queue's consumer (hermet::bindings!() gives bindings::AI)
#[derive(serde::Deserialize)]
struct Answer { choices: Vec<Choice> }
#[derive(serde::Deserialize)]
struct Choice { message: Message }
#[derive(serde::Deserialize)]
struct Message { content: Option<String> }

pub async fn summarize(ctx: context::Queue, post: Post) -> Result<(), Retry> {
    let text = /* … read the post from D1; stop here if it has its summary … */;
    let input = serde_json::json!({
        "messages": [{ "role": "user", "content": format!("Summarize this in one sentence:\n{text}") }],
        "max_completion_tokens": 1000,
        // This model reasons before it answers unless it is told not to, and the reasoning is billed as output
        "chat_template_kwargs": { "enable_thinking": false },
    });
    let answer: Answer = ctx.ai(bindings::AI)?.run("@cf/google/gemma-4-26b-a4b-it", input).await?;
    /* … save the text of the first choice … */
    Ok(())
}
```

- **`ctx.ai(AI)?` returns the workers-rs `Ai`.** `run(model, input)` takes any `serde::Serialize` value and reads the answer as the type you ask for (`serde::Deserialize`). `run_bytes(model, input)` returns the answer as a stream of bytes, for a model that answers audio or an image. Input and answer differ per model and are on the model's page in [Cloudflare's list](https://developers.cloudflare.com/workers-ai/models/). Hermet has no types for them.
- **Where a site can call a model: forms, `Api::post`, webhooks, program APIs, scheduled jobs, a queue's consumers and the handler of incoming email** (`ctx.ai` in each). Pages, Server Islands and `Api::get` cannot: what they receive has no `ai`, so a call there does not compile (`scripts/check-get-deps.mjs`). A call costs money, and a GET arrives when someone merely follows a link or a crawler comes by. Save the answer, and let the page read it.
  - A [Durable Object](#durable-objects-state-in-one-place) class is outside that check. It receives the Worker's whole `Env`, the AI binding included, and an `Api::get` or a Server Island can call a class. That such a call does not reach a model is yours to keep.
- **Call the model from a queue's consumer when the visitor does not have to wait for the answer.** The form answers at once, and a call that fails is made again by the [queue](#queues-background-jobs-and-retries). Set `retry_delay`, because a model that is out of capacity now is likely to be so a moment later. A message can be delivered more than once, also while the first delivery is still at work, and a second call is billed too. So check first whether the answer is saved already, and mark the row as taken, for a limited time, before the call (`src/claim.rs` in the sample below).
- **Each call is billed** by what is sent and what is answered, over a daily free allowance ([pricing](https://developers.cloudflare.com/workers-ai/platform/pricing/)). For a form or an API anyone can use, limit the requests ([Limiting requests](#limiting-requests)), the length of the text and the length of the answer (`max_completion_tokens` for the model above; the name differs per model). A model that reasons before it answers uses part of that limit for the reasoning, and may be stopped before it writes the answer: turn the reasoning off where the task does not need it.
- **What a model answers is text from outside.** Someone who writes the text a model reads can steer the answer. A template escapes it as it does any value. Do not let an answer alone decide what a person may do or see.
- **An error is a `worker::Error` with Cloudflare's code in its text**, such as `3040` (out of capacity) or `3036` (the daily free allowance is used up). [Cloudflare's list](https://developers.cloudflare.com/workers-ai/platform/errors/) has them all. Cloudflare also retires models: a call to one that is gone fails, so keep the name in one place.
- **A Worker has one AI binding** at most, as at Cloudflare. A second one is refused by `hermet check`. There is nothing to create at Cloudflare for it, and `hermet deploy` sends it with the Worker.
- **Not supported**: a streamed answer to the browser, Vectorize, and the options of AI Gateway.

**Locally the site supplies the answers.** `hermet dev` calls no model. It reads `dev/ai.json` in the site folder, which is meant to be committed: the tests use it too.

```json
{
  "@cf/google/gemma-4-26b-a4b-it": [
    { "when": "The model is busy today.", "error": { "code": 3040, "message": "Capacity temporarily exceeded" } },
    { "answer": { "choices": [{ "message": { "role": "assistant", "content": "A summary." } }] } }
  ],
  "@cf/deepgram/aura-2-en": [{ "file": "hello.mp3" }]
}
```

- **Each model has a list of entries, and the first one that fits the call answers it**, every time. `when` fits a call with that text in any string of its input. An entry without `when` fits every call, so it is the last of its list.
- **An entry has one of three**: `answer` (the JSON the model would answer), `file` (a file in the folder `dev`, sent as bytes for `run_bytes`), or `error` (`code` and `message`, which reach the site's code as Cloudflare's errors do). To try a failure in the browser, send a text that has the `when` of an `error`.
- **A call that nothing fits fails**, and the output of `hermet dev` names the model. There is no made-up answer.
- A mistake in the file (a key that is misspelled, an entry that can never be reached, a file that is not there) is reported before the site is served. A change to the file, or to a file it names, is served like any other change.
- **These are the answers you wrote, not what the model says.** Copy the shape from the model's page. To see real answers, deploy the site under another name with a [mode](#the-settings-and-how-they-follow-cloudflares-cloudflareconfigts) of its own, and try it there. Those calls are billed.

[`examples/summaries`](examples/summaries/README.md) has the whole flow: a form, a queue, a call that is retried, and a test that runs on `hermet dev`.

### Durable Objects (state in one place)

A Durable Object is an instance of a class the site writes, found by a name, with storage of its own. Cloudflare runs one instance per name and hands it its requests in order, so the class reads and writes its state without a lock or a transaction: a counter that is exact, a room people post to, a document several people change at once. A site declares the class in `cloudflare.rs`, writes it in Rust, and calls it from its handlers. A connection that stays open is a [WebSocket route](#websocket-routes-rooms), whose rooms run on two classes of Hermet's.

```rust
// cloudflare.rs
pub const COUNTER: DurableObject = DurableObject::binding("COUNTER");

Worker::new("my-site")
    .env(COUNTER, bindings::durable_object().export_name("Counter"))
    .exports([exports::durable_object("Counter").storage("sqlite")])
```

```rust
// src/counter.rs: the class, written with workers-rs
use worker::*;

#[durable_object]
pub struct Counter {
    state: State,
}

impl DurableObject for Counter {
    fn new(state: State, _env: Env) -> Self {
        Self { state }
    }

    async fn fetch(&self, _req: Request) -> Result<Response> {
        let storage = self.state.storage();
        let mut count: u32 = storage.get("count").await?.unwrap_or(0);
        count += 1;
        storage.put("count", count).await?;
        Response::ok(count.to_string())
    }
}
```

```rust
// a handler: the namespace of the class's objects, one object by its name, a request to its fetch
let counters = ctx.bindings().durable_object(bindings::COUNTER)?;
let mut reply = counters.get_by_name("home")?.fetch_with_str("https://counter/add").await?;
let count: u32 = reply.text().await?.parse().unwrap_or(0);
```

- **The class is workers-rs's, as it is.** `#[durable_object]` on a struct and `impl DurableObject` for it (`new`, `fetch`, and `alarm` for a class that wakes itself). Hermet wraps nothing and adds no type of its own. The built Worker exports the class under the struct's name, beside the Gate and the Shared Renderer; `src/lib.rs` needs the module and no entry for it, and the `worker` crate needs no feature. Where the site's crate is also compiled natively (its tests, a render program), put the class under `#[cfg(target_arch = "wasm32")]`, as `examples/counter` does.
- **One name in three places**: the struct (`Counter`), the declaration (`exports::durable_object("Counter")`) and the binding (`.export_name("Counter")`). The build compares them: see the mistakes it catches below.
- **`ctx.bindings().durable_object(COUNTER)?` returns the workers-rs `ObjectNamespace`.** `get_by_name("home")?` is the object of that name (made when first called), and `fetch_with_str` or `fetch_with_request` sends it a request, which arrives at the class's `fetch`. The request goes to the object and not to the network: of the URL, only what the class reads matters (its path, its query). What the request and the answer carry is the site's to choose (a path and text, JSON). The constant comes from `hermet::bindings!()`, and one of another kind does not compile (`ctx.bindings().durable_object(bindings::DB)`).
- **Where a site can call a class: wherever it reaches D1 and KV by `bindings()`**: forms, `Api::post`, `Api::get`, Server Islands, webhooks, program APIs, scheduled jobs and consumers. A call can read and can change the object's state. That a GET changes nothing is the site's to keep, as it is with D1.
- **Not from the `load` of a shared page.** What such a `load` receives (`Shared`) has no Durable Object, so the call does not compile (`scripts/check-get-deps.mjs`): the page's HTML is cached and served to everyone. To show an object's state on such a page, read it in a Server Island, which runs for each request (`examples/counter` shows its number that way).
- **Storage is named as Cloudflare names it.** `"sqlite"` for a new class. `"legacy-kv"` is for a class that already exists at Cloudflare with that storage; the Workers Free plan has SQLite only. Another value is refused by the build.
- **Every mode declares the same classes**, because the site's code is one (`config.bindings_differ`). The objects belong to the Worker: two modes that deploy Workers of different names (`my-site`, `my-site-dev`) share none. The entries for a rename or a deletion may differ per mode, since one mode can be deployed before another.
- **`hermet deploy` sends the declaration, and Cloudflare creates the class.** Nothing is created beforehand. `cloudflare.rs` says which classes exist now, and Cloudflare compares that with what the Worker has: there is no list of numbered migrations to keep (Wrangler's `migrations` is not used). The deploy prints what was done, as soon as the Worker is uploaded:

  ```
  Worker uploaded. Durable Object classes (in effect from this upload on, also if a later step fails):
    Durable Object classes created: Counter
  ```

- **To rename a class, say where the old name went.** Rename the struct, declare the new name with its storage, name it in the binding, and keep the old name as an entry that points to the new one. The deploy moves the objects and their data to the new class and says `Durable Object classes renamed: Counter to Room`.

  ```rust
  .env(COUNTER, bindings::durable_object().export_name("Room"))
  .exports([
      exports::durable_object("Room").storage("sqlite"),
      exports::durable_object("Counter").renamed_to("Room"),
  ])
  ```

- **To delete a class, say so**: take the struct out of the code and the binding out of `cloudflare.rs`, and declare `exports::durable_object("Counter").deleted()`. **The deploy that carries it out deletes every object of the class with its data, and this cannot be undone.** The line in `cloudflare.rs` is the confirmation: the deploy asks nothing more, and says `Durable Object classes deleted, with their objects and their data: Counter`. Cloudflare refuses a deletion while the code still exports the class, and so does the build.
- **A class that is merely gone from `cloudflare.rs` is not deleted.** When the Worker at Cloudflare has a class that the mode declares in no form, Cloudflare refuses the upload and changes nothing; the deploy stops, names the class, and gives the two lines to choose from (declare it with its storage and keep the code, or declare it deleted).
- **An entry for a rename or a deletion can be taken out once it is done.** The next deploy says which (`Durable Object entries that have no effect any more and can be taken out of cloudflare.rs: exports::durable_object("Counter")`). Leaving it in does no harm.
- **Locally the classes run in the same Worker, with their storage kept**: see [`hermet dev`](#development-workflow-with-or-without-wrangler).
- **Two things are called `DurableObject`.** `hermet_config::DurableObject` (in `cloudflare.rs`) and `hermet::DurableObject` are the type of the binding's constant, as `D1` and `Kv` are; `worker::DurableObject` is the trait a class implements. A site's code names the constant (`bindings::COUNTER`) and rarely the type, so the two seldom meet. A file that imports both `hermet::*` and `worker::*` writes the one it means with its path.
- **Not in Hermet yet**: a WebSocket passed on to a class the site writes itself ([WebSocket routes](#websocket-routes-rooms) run on Hermet's classes), a class of another Worker, a transfer of a class between Workers, and Containers.

### WebSocket routes (rooms)

A WebSocket route is a path where the site accepts a connection that stays open: a room people post to, a page that shows a change as it happens. The Gate answers the handshake and decides who may connect, as it does for a form or an API, and passes the connection to a room. A room is a Durable Object that Hermet runs: Hermet's code in it holds the connections, and the site's code is told when one opens, sends a message or closes, and decides what is sent to whom. A handler can send to a room as well. The sample is `examples/rooms`.

**Upgrading a site that used WebSocket routes on `main` before 0.11.0.** During a single Worker deploy the Gate may switch to the new connection header while an active room still expects a query parameter. The handshake can temporarily fail with HTTP 503. Retry with a fresh connection after a short backoff. The Gate never retries with connection data in the URL. An updated room still accepts the previous Gate's request. This transition does not affect upgrades from 0.10.0, which had no WebSocket routes.

```rust
// cloudflare.rs: the state of the site's WebSocket routes, per mode
Worker::new("my-site").websockets(WebSockets::Enabled)
```

```rust
// src/lib.rs, beside the Gate and the Shared Renderer: Hermet's two Durable Object classes for the routes
hermet::websocket_classes!(manifest::app());
```

```rust
// The route's typed constant: its ID, and the types of what it receives from a browser, receives from a handler,
// and sends to browsers
pub const CHAT: WebSocketRoute<Post, Notice, Line> = WebSocketRoute::new("chat");

// The manifest
app.websocket(
    hermet::websocket_route!(routes::CHAT, "/rooms/{room}/ws", |ctx| async move {
        Ok(Room::named(ctx.params().require("room")?))      // which room, or a refusal: runs in the Gate
    })
    .opened(|ctx, connection| async move { Ok(connection.reply(&Line::hello(ctx.room_name())).await?) })
    .message(|ctx, connection, post: Post| async move { Ok(ctx.send_to_room(&Line::said(connection.id(), post)).await?) })
    .closed(|ctx, connection| async move { Ok(ctx.send_to_room(&Line::left(connection.id())).await?) })
    .from_handler(|ctx, notice: Notice| async move { Ok(ctx.send_to_room(&Line::notice(notice)).await?) }),
)

// A form, an Api::post, a webhook, a queue's consumer or the scheduled job
ctx.room(routes::CHAT, "lobby").send(&Notice { .. }).await
```

```js
// A Client Island opens the connection from the page (src/components/room.html in examples/rooms)
const url = new URL("/rooms/lobby/ws", location.href);
url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
const socket = new WebSocket(url);
socket.addEventListener("message", (event) => show(JSON.parse(event.data)));
socket.send(JSON.stringify({ text: "hello" }));
```

**Rooms and routes**

- **A room is named by the route's ID and the room's name.** `chat` with `lobby` is one object; a room of the same name under another ID is another room. The function of the route names it with `Room::named(…)`, and a handler with `ctx.room(routes::CHAT, "lobby")`. A room name is at most 512 bytes of UTF-8 (a longer one is answered 404 at the handshake and `RoomNameTooLong` to a handler).
- **The ID is apart from the URL.** A route whose URL changes keeps its rooms and what they stored as long as the ID stays; a new ID on the same URL starts new rooms. An ID is 1 to 64 bytes of lowercase letters, digits, `_` and `-`, and begins with a lowercase letter (checked where the constant is written).
- **A route is registered with `hermet::websocket_route!(…)`**, and in no other way: the macro gives the value for `App::websocket` and is how the build learns of the route (below). The constant is also what a handler names the route with, so a message of another type than the route's does not compile.
- **The route's function chooses the room, in the Gate.** It receives `context::WebSocket` (the session, the route's values and what a GET handler may use) and answers with the room or a refusal (`Reject::Forbidden`, `Reject::NotFound`, …). **Who may enter which room is decided here, by the site**: a room named by a value of the path alone lets everyone who may connect to the route enter every room. A room per member, or a room the function first looks up in D1 to see that the member belongs to it, is written in this function.
- **A route's URL is chosen with the pages**: among routes, GET APIs, pages and files that match a path, the one whose fixed segment comes first wins. Two of them with the same shape (a route at `/rooms/{room}/ws` and a GET API or another route at `/rooms/{name}/ws`) stop the manifest at startup, whichever is registered first.

**The handshake**

| A request at the route's URL | Answer |
|---|---|
| A handshake from a page of the site (`Origin` is the site's; `Sec-Fetch-Site`, if sent, agrees) | The route's function, then 101 |
| From another origin, with no `Origin`, or with `Origin: null` | 403 |
| A guest on a route with `only_for` | 401 |
| A member of another type than `only_for` names | 403 |
| Over the route's `limit` | 429 |
| The route's function refuses | Its refusal (403, 404, …) |
| A room name over 512 bytes | 404 |
| Not a handshake (a plain GET) | 426 |
| A mode whose routes are stopped | 503 |

- **A handshake must come from a page of the site.** It is a GET that carries the visitor's cookies, and a browser lets any page open a WebSocket to any host, so the Gate requires an `Origin` that is the site's own. Unlike a form, a handshake with no `Origin` is refused.
- **What a room learns about who connected comes from the Gate**: the connection's ID, the route's values, and for a member the user and the member type of the session. Nothing the browser sends is taken for it.
- **The page's policy already allows the connection**: `connect-src 'self'` lets a page connect to its own host (seen in Chromium on `hermet dev`, where a page of another host name was refused).

**The site's part in a room**

- **Four callbacks**, each optional: `opened` (a connection was accepted), `message` (a message from a browser), `closed` (a connection closed or ended with an error, reported once), `from_handler` (a message from a handler). They run in the room's object.
- **What a callback is given** is of two kinds. About the room, in every callback, `context::Room<Line>` (with the type the route sends to browsers): `ctx.route_id()`, `ctx.room_name()`, `ctx.send_to_room(&line).await` and `ctx.storage()`. About the connection, in `opened`, `message` and `closed`: `connection.id()`, `connection.param("room")` (the route's values at the handshake), `connection.user()` and `connection.member()` (`None` for a guest), and `connection.reply(&line).await` to answer the sender. **None of them is given a socket**: a message leaves only through Hermet's send, which is what lets `only_for` hold however the callbacks are written.
- **`ctx.send_to_room` reaches everyone in the room.** Nothing that belongs to one person goes there; what is for the sender alone goes with `connection.reply`. Both are awaited: before a message goes to a member's connection the room may check that member's session (**Members**, below), and most sends wait for nothing.
- **`ctx.storage()` is the room's own storage**, for the site's keys alone: `get`, `put`, `delete` and `list(prefix)`, with values stored as JSON. What Hermet keeps in the same object is not reached through it. A room that keeps what was said saves it first and sends after the save has succeeded.
- **A callback that answers an error is logged, and the connection stays open.** An `opened` that fails closes that connection (1011).
- **The room's alarm is Hermet's.** Timed work of the site's own in a room is not in Hermet yet; meanwhile the scheduled job can send to a room through `ctx.room(…)`, to the minute.

**Messages**

- **Each route declares three types**: from a browser, from a handler, to browsers. On the wire a message is JSON, sent as UTF-8 text; Hermet turns the text into the type before it calls a callback, and a value into text when it sends. A `String` travels as a JSON string.
- **A message is at most 65,536 bytes of JSON** (`WEBSOCKET_MESSAGE_MAX`), each way. From a browser it is the text as received that is measured.
- **A message from a browser that does not fit closes the connection, and no callback is called.** The Close code says why:

  | Received | Close code |
  |---|---|
  | A message over the largest size | 1009 |
  | A binary message | 1003 |
  | Text that is not JSON, or JSON that is not a value of the route's type | 1008 |

  A refusal that comes after the value was read (an empty post, a member who may not do this) is the site's, in its callback.
- **A message from the room that is over the largest size is sent to no one**: `send_to_room` and `reply` answer `RoomSendError::TooLarge` with both sizes, and the connections stay open.
- **A handler's send** is on what a handler that may change something receives (`context::Form`, `context::AccessForm`, `context::ApiPost`, `context::LoggedInApiPost`, `context::AccessApiPost`, `context::Webhook`, `context::ProgramApi`, `context::Queue`, `context::IncomingEmail`, `context::Cron`), and not on the context of a GET entry point. It arrives at `from_handler`, apart from the messages of browsers. `Ok` says that the callback succeeded; it says nothing of how many connections the room has, and a room with none succeeds when its callback did. Otherwise it answers `WebSocketSendError`: `TooLarge { actual_bytes, max_bytes }`, `RoomNameTooLong`, `NotJson` and `NotRegistered` (the constant is no route of this manifest) before the room is called; `Stopped` (the routes are stopped in this mode), `NoCallback` (the route has no `from_handler`), `CallbackFailed` and `Unreachable` after.

**Members**

```rust
hermet::websocket_route!(routes::CHAT, "/rooms/{room}/ws", room_of)
    .only_for([PAID])                              // a guest: 401; a member of another type: 403
    .limit(Limit::brake(BRAKE).per_route())        // over the limit: 429

// A login that says how the closing of the earlier session's connections went
let started = ctx.sessions().start_with_disconnect(user, PAID, &[]).await?;   // Started { cookie, closing, retry }

// A logout that says how the closing of the session's connections went
let ended = ctx.sessions().end_with_disconnect().await?;      // Ended { cookie, closing, retry }
// … answer with ended.cookie; when ended.closing is Closing::Pending or Closing::Unrecorded, keep ended.retry (text):
// with Unrecorded the site calls again (from a queue's consumer, for example), with Pending it may
ctx.sessions().retry_session_disconnect(&value).await?;       // Closing

// A revocation, under an operation ID the site made and saved first
let operation = OperationId::generate()?;
ctx.sessions().revoke_user_with_disconnect(&user, Some(&operation)).await   // Revoked { closing, operation }

// One user out of one room: first update who may enter, then
ctx.room(routes::CHAT, "lobby").disconnect_member(&user, &operation).await  // Closing
```

- **`only_for` and `limit` are declared on the route and decided by the Gate**, as on a form, before the route's function runs.
- **Inside the room**, add `.max_connections_per_room(8)` to refuse new handshakes with 429 while eight connections are open. The cap counts connections, so one visitor can occupy all eight places. Allow for multiple tabs and shared networks when choosing the cap and handshake limit. Add `.messages_per_connection(30, Per::Minute)` to close a connection with 1008 on the thirty-first incoming text message in a clock minute, before calling the handler. The count survives hibernation and starts over on reconnect. Both settings are optional and independent of handshake limits.
- **A limit counts the handshakes of the route, not of a room.** At `/rooms/{room}/ws`, `per_route()` is one count for every handshake into every room, and `per_client()` one count for each client, whatever rooms it connects to. Leave room in the number for connections that are made again: after a deploy, the pages of every room connect again.
- **Every connection that comes with a session is that member's**, on a route without `only_for` as well: the callbacks read the user and the member type, and the connection ends with the session. A guest's connection is touched by none of this.
- **`only_for` holds for the whole time a connection is open**, not for the handshake alone:
  - at the time a session expires, the room closes its connections, and from that time nothing is sent to them and a message from them reaches no callback;
  - before handling a message or sending, the room applies the current route's member list (4403 if access changed) and checks that the session key is still present (4401 if removed). Member connections opened before rooms recorded key numbers must reconnect once. Idle rooms check when active again. A room still waiting for a newer key returns 503 at the handshake. Retry after the rollout. A connection closed by a policy change still gets its `closed` callback when the route exists.
  - a room running a new deployment applies any shorter session TTL before sending or handling messages. A deployment alone does not wake an idle room, so the socket itself may stay open until its previous alarm. Increasing the TTL does not extend a connection past the expiry set at its handshake.
  - once a session has been ended (a logout, a login that ends the earlier session, `revoke_user`), no new connection is permitted for it, also when the handshake and the end overlap, and the rooms are told to close its connections. This holds for a logout that reached a location where KV did not show the session yet, too: the record is told of every logout, so a handshake that comes after it elsewhere is refused (see "When a logout fails" under [Members-only pages](#members-only-pages) for what the record keeps of such logouts);
  - a room does not rest on being told: before it sends to a member's connection, or passes on a message from one, it checks the session against the session store itself if it was last confirmed a minute ago or more (next point);
  - once a closing has been answered `Closing::Complete`, the room sends nothing to the covered connections, passes no message from them to the site, and refuses any covered handshake still in progress. A socket can stay open until its peer answers the Close. The site's `closed` callback runs on a close or terminal error and can therefore follow `Complete`.
- **The end of a session tells the rooms the session is in now**, not every room it was ever in. The record of the user's connections lists, for each session, the rooms in which a connection of it can be. When the session's last connection in a room closes (the browser closes it, the connection fails, or `disconnect_member` closed it), the room tells the record, and the record takes the room out of the list. So a session that visits one room per document keeps a list, a record and a logout the size of the rooms it has open:
  - **A room stays in the list while it can still hold a connection of the session**: while another connection of the session is open there (two tabs), and while a handshake of the session is being accepted there. The record numbers each use of a registration in the order it carries them out, and takes the room out only when no use there is numbered higher than the last one the room saw: a handshake whose use reaches the record after the room looked keeps the room, whatever the order in which the two calls arrive. The numbers are those of one record: a record that holds nothing is deleted, and the next one counts again, so the room also says which record gave the number (a random ID each record takes), and a record does not act on another's. A handshake to the room after that puts it back.
  - **A room that is not taken out stays in the list** while the end of the session would tell it as before: after a room or a record of 0.11.0 or earlier (neither has this), a call to the record that failed (it is tried once), and a connection that is cut without the room hearing of it (a deploy that resets the room). It is taken out the next time the session connects to that room and its last connection there closes: that use gives the room a number again. When the session does not come back to the room, it stays until the session expires. Such an entry costs a notice at the end of the session and nothing else: it can never let a connection stay open, only tell a room that has none.
  - **The connections the end of a session closes tell the record nothing**: their rooms are those the end has told already.
- **A room checks its members' sessions itself, in the session store.** The end of a session is told to the rooms through the record of the user's connections, and that path can fail (`Unrecorded`, below). So before a room sends to a member's connection, and before it passes a message from one to a callback, it looks at when that session was last confirmed (first by the Gate, at the handshake). If that was 60 seconds ago or more, the room reads two keys of the session KV: the marker a logout writes for the rooms, and the user's revocation marker.
  - A session that has ended: the room closes the connection (4401) and sends it nothing.
  - A session neither marker ends: it is confirmed for the next 60 seconds.
  - A marker that could not be read (KV did not answer within 3 seconds): the connection stays open, **nothing is sent to it, and no message from it reaches a callback**, until a later check can read the markers. What was not sent meanwhile is not sent later, and a message from the browser that was not passed on is dropped.
  - **After a read that failed, the room reads nothing for 10 seconds, and that wait is the room's, not one connection's.** During it, members whose session was confirmed in the last 60 seconds receive as usual. A member who becomes due in those 10 seconds is not checked either: they are held back like the ones whose markers could not be read, although nothing may be wrong with their session, until the room's next read (10 seconds after the failure at the earliest), which checks everyone who is due. So one user's marker that cannot be read can hold other members of the same room back, for up to 10 seconds after each failed read. Without the wait, a room would wait for KV again at every send while KV does not answer.
  - **The browser is not told that a message was dropped.** `WebSocket.send` has returned by then, and nothing comes back for a message the room did not pass on, as nothing comes back for one that was on its way when the connection closed. A site that needs a message to arrive confirms it itself: the callback replies with the ID of the message it handled (a variant of the route's `Send` type), and the page sends again what was not confirmed. In the other direction, a page that must not miss what the room sent while it was held back reads the current state again (from a page or an API) and does not count on having received every message.
  - **This gives no fixed time by which an ended session stops receiving.** The check is made once a minute at most, and it reads what KV shows at the room's location; Cloudflare names no upper bound for a KV write to be seen everywhere ("60 seconds or more"). It is the net under the closing through the record, which closes at once.
  - Nothing wakes a room for the check: it is made when the room is about to send to a member's connection, and when it has received a message from one (for the sender, before the callback).
  - **What it costs**: KV reads are billed per key. A check reads one key for each session and one for each user among the connections that are due, however many connections share them (three tabs of one session: two keys), in operations of up to 100 keys. A room that sends at least once a minute to members who each have one session reads two keys a minute per member: about 2,900 a day for each member connected around the clock. A message from a member reads too: the sender's two keys, if the sender is due. A room that neither sends to a member nor receives from one reads nothing. A member in several rooms is checked by each room.
  - **While a check reads, the room handles nothing else.** The read runs under the Durable Object's `blockConcurrencyWhile`, which is what keeps messages leaving a room in the order of the sends, and a callback from being interleaved with another at its send. Everything that reaches the room meanwhile waits for the read: members' messages, handshakes into the room, a handler's send, the notices that close connections. The wait is the time KV takes to answer, and **3 seconds at most for one check, however many keys it reads**: the operations of 100 keys are all made at once and share the one limit, they are not made one after another (a check of 250 keys is three operations, and still 3 seconds at most). A key that was not read by then is read at a later check, and after a read that failed the room does not read for 10 seconds (above), so a KV that does not answer holds a room back for 3 seconds in every 13 at most. A notice that closes connections waits 10 seconds for its room, so one that arrives during a read is still confirmed. One limit of Cloudflare's applies to very large checks: an invocation has at most six connections waiting for an answer at once. If a bulk read counts as one, a check of more than 600 keys (more than 300 members due at the same send, each with a session and a user of their own) has operations that begin only when earlier ones are answered, within the same 3 seconds; what they do not read is read at a later check, and those members are held back until then.
- **`start`, `end` and `revoke_user` answer as before**, and on a site with a route they hand the connections of the sessions they end to the closing. The calls that are added (`start_with_disconnect`, `end_with_disconnect`, `revoke_user_with_disconnect`) answer how it went: `Complete` (every room has confirmed), `Pending` (the session is ended, the record of the user's connections has it, and a room has not confirmed yet) or `ExpiredUnconfirmed` (the sessions' expiry has passed without a room's confirmation: nothing is sent any more, and there is nothing left to do). The end of the session stands in every case: a logout answers with its cookie whatever the closing says. `start_with_disconnect` answers the closing of the session the login replaced (`Complete` when it replaced none), and the login answers with `Started::cookie` whatever it says.
- **`Unrecorded` is the answer when the record itself did not answer.** A call that closes connections tells the record up to three times (the second try 150 ms after the first failed, the third 600 ms after the second; no try begins later than 3 seconds after the first), each time with the same session, operation ID and time of revocation, so a try covers nothing the first did not. The 3 seconds bound when a try begins (looked at before a wait and after it), not how long one call to the record takes: Hermet sets no time limit on a call, which ends when the platform answers it or fails it. When none is answered, `end_with_disconnect`, `start_with_disconnect` and `retry_session_disconnect` answer `Unrecorded`: the session is ended, it is not known whether the record has the end, and **it is not guaranteed that anything tries again** (where the record saved the end and only its answer was lost, the record's own retries go on; where it saved nothing, nothing does). The site calls `retry_session_disconnect` with `Ended::retry` (after a login, `Started::retry`) until the answer is another one. Until the record has the end, a connection of the session is closed by its room's own check (above), which has no fixed time: the retry is what closes it promptly. `end` and `start` end the session all the same and say this in the log as an error. (One logout fails in this state: that of an ID the session KV does not show, when the marker for the rooms cannot be stored either; see "When a logout fails" under [Members-only pages](#members-only-pages).) `revoke_user_with_disconnect` and `disconnect_member` answer an error instead (below), and are called again under the same operation ID.
- **A logout sent again asks the record as well.** When the cookie's ID already has its logout marker (an earlier logout stored it, or a logout of the same session runs beside this one), the session has ended and nothing is written in KV. The logout tells the record of the user's connections of the end all the same and answers what the record says, so `Complete` means the same whichever attempt answered it. The logout marker is stored before the record is told, so a logout cut short between the two (the request ended there, or the record did not answer a logout made with `end`, which gives no value to retry with) left the record without the end: the logout sent again gives it, and the record tells the rooms. The answer is what the record says, as for a first logout: `Complete` once every room has confirmed, `Pending` with the value for `retry_session_disconnect` while a room has not (a room that cannot be reached keeps it `Pending` however often the logout is sent again), and `Unrecorded` with that value while the record does not answer. The end is told as that of a session KV showed, which it was, with the expiry the cookie carries (400 days for a cookie of the form before the expiry), and it is not counted among the 64 ends of sessions KV did not show. Before 2026-12-14, such a logout answered `Complete` without asking the record.
- **Hermet tries a `Pending` closing of an ended session again by itself**: the call that ended the session tells each room once, and the record's alarm follows 5 seconds after a try that failed, then twice as long each time, up to an hour (each interval a tenth shorter or longer). The site can ask again as well: `retry_session_disconnect` with the value of `Ended::retry` or `Started::retry` (text, which can go into a queue's message and is no credential), or `revoke_user_with_disconnect` under the same operation ID. Running `revoke_user` a second time is not a retry: it would also end a session the member has started since.
- **`disconnect_member` closes one user's connections in one room**, for every session of theirs. The session is not ended, and the user's connections in other rooms stay. **The site first updates who may enter, then calls it**, and the route's function decides a later handshake from that update, in a store that answers with what was written (D1; Workers KV can answer with the value of before for a while). On `Pending` or an error the site calls again under the same operation ID, which closes nothing permitted since. **Let the member in again only after `Complete` or `Pending` came back under that ID.**
- **An operation ID** (`OperationId`) is a UUIDv7, good for 24 hours from the time in it; the site makes it (`OperationId::generate()`) and saves it before the first call, so that it can call again when the answer was lost. The same ID with another room or another kind of operation is refused (`OperationRefused::Conflict`), and so is one past its 24 hours.
- **What the browser sees**: a connection closed for its member carries the Close code 4401 (the session ended or expired) or 4403 (taken out of the room); a handshake with a session that has ended is answered 401, and one the room refuses after `disconnect_member` 403.
- **`revoke_user` and `revoke_user_with_disconnect` answer an error when the record of the user's connections does not answer** in its three tries: the record alone writes the user's revocation time to the session store (see "Revocations that overlap" under [Members-only pages](#members-only-pages)), so the call has revoked nothing that is known. The record may have fixed the revocation all the same when only its answer was lost. It then writes the time by itself, and the call under the same operation ID finds the operation and keeps its time.
- **All of this holds in a mode whose routes are stopped** (`WebSockets::DisabledKeepData`, below) as it does where they are on: the end of a session, a revocation and `disconnect_member` reach the record and the rooms, the answers mean the same, and Hermet's own retries go on. A member whose session ends while the routes are stopped has no connection left when they are on again.

**The state of the routes, per mode**

`cloudflare.rs` says which state a mode is in, so that the day a route is taken out and the day the rooms' data is deleted are chosen apart. The line in `src/lib.rs` is the same in every mode.

| Written on the Worker | At a deploy | With a route in the manifest, the build |
|---|---|---|
| `.websockets(WebSockets::Enabled)` | Hermet's two classes are declared; the routes accept connections and messages | Goes on |
| `.websockets(WebSockets::DisabledKeepData)` | The two classes and their data stay; a handshake is answered 503 and a handler's send `Stopped`. What closes a member's connections goes on working | Goes on, and names the routes that are stopped |
| `.websockets(WebSockets::DeleteData)` | **The two classes are deleted, with everything the rooms of every route stored. This cannot be undone** | Stops before anything is sent: take the routes out, or keep the data |
| Nothing | No class of Hermet's, and none of the routes' code in the Worker | Stops, names the mode and the routes, and says to write the state |

- **Two classes for the whole site**: `HermetWebSocketRoom` (the rooms) and `HermetWebSocketRegistry` (the record of a member's connections, which is also the record that orders the user's revocations; a mode without routes can have it alone, with `.revocation_record(RevocationRecord::Enabled)`). A route creates no class of its own. The two names are reserved, and the site's code cannot reach their bindings: only Hermet calls a room. The Worker has the two bindings with the routes on and with the routes stopped; which of the two it is, a variable Hermet writes beside them says (`HERMET_WEBSOCKET_STATE`, a name the site cannot give a binding of its own).
- **The build reads the routes from the built Worker**, without running it: `hermet::websocket_route!` leaves the route's ID there, once for each place in the code that registers a route. One ID at two places stops the build; a constant that nothing registers is no route.
- **Stopping takes effect where the new code runs**, not at the moment the deploy is answered: the new Gate refuses, and a room that has started on the new code closes the connections it holds. A room that is asleep keeps its connections until something wakes it, and nothing is sent to them in between: a handler's send calls no room from a stopped mode.
- **The end of a session wakes a stopped room.** A stopped mode keeps Hermet's bindings to the two classes for this: a logout, a login that ends the earlier session, `revoke_user` and `disconnect_member` reach the record of the user's connections, the record tells the rooms, and a room that is told closes the connections the notice covers (4401 or 4403) and then every other connection it holds (1001). So a connection that outlasts a stop is one whose session did not end during it.
- **A deploy can close the connections of a room in use.** A page connects again, as the Client Island of `examples/rooms` does, and asks the room for what it missed (there, the room answers every new connection with what it kept).
- **On `hermet dev`** the two classes run in the same local Worker as the site, the handshake and the refusals are the same, and what the rooms store is kept with the other local storage (`.hermet/dev/<mode>/state`; `--fresh` empties it).
- **A route taken out of the manifest** leaves its rooms where they are for as long as the mode keeps the two classes (`Enabled` or `DisabledKeepData`). A room of it that wakes closes the connections it holds, and the end of a session is still told to the record and the rooms, with no route left in the manifest as well.
- **A site without a route, in a mode that says nothing of WebSocket routes,** has none of this in its Worker, and its handlers answer as before.
- **Not in Hermet yet**: messages in bytes (bytes can travel encoded as text), timed work of the site's own in a room, a WebSocket passed on to a class the site writes itself, and a connection out from the Worker to another server.

### Limiting requests

A public form or API needs a brake: a contact form must not let one client flood the owner's inbox, and a login form must not be tried without end. Hermet has two limiters for it, with different jobs: a brake, counted by Cloudflare's Rate Limiting binding, which slows a flood down, and an exact limit, counted in the site's D1, which holds a number. The brake comes first here; the exact limit is under [A number that holds](#a-number-that-holds-limitexact).

```rust
// cloudflare.rs
pub const BRAKE: RateLimit = RateLimit::binding("BRAKE");
pub const LOGIN: RateLimit = RateLimit::binding("LOGIN");

Worker::new("my-site")
    .compatibility_date("2026-11-13")
    // namespace: a positive whole number of your choosing, unique in the Cloudflare account.
    // simple(limit, period): how many calls with one key pass in each period; the period is 10 or 60 seconds
    .env(BRAKE, bindings::rate_limit().namespace("1001").simple(30, 60))
    .env(LOGIN, bindings::rate_limit().namespace("1002").simple(10, 60))
```

```rust
// The manifest: a limit at the entrance of a form or an API (hermet::bindings!() gives bindings::BRAKE)
.form(Form::at("/contact", contact::receive).limit(Limit::brake(bindings::BRAKE).per_client()))
.api(Api::post("/api/vote", vote::cast).limit(Limit::brake(bindings::BRAKE).per_client()))

// A handler: a key that comes from the body
pub async fn login(ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
    let email = /* … checked input … */;
    ctx.limit(bindings::LOGIN, &email).await?; // 429 when this account was tried too often
    /* … check the password, start the session … */
}
```

- **It is a brake, not a quota.** Cloudflare counts approximately and per location, and says itself that calls can exceed the limit. Measured on Cloudflare (2026-12-05, one key, every call answered by one location): with a limit of 3 per 60 seconds, 50 of 110 calls in 63 seconds passed; with a limit of 100 per 60 seconds, all of 520 calls in 7 seconds passed. So the binding slows a flood down, and a small number is not held by it. For a number that must hold ("20 emails in an hour"), use `Limit::exact`, below.
- **Pages** accept the same limits after the cache policy, for example `Page::at("/desk", desk).cache(Cache::None).limit(Limit::brake(BRAKE).per_client())`. GET and HEAD share a count for the registered pattern. The Gate counts each visit once before rendering or starting any Server Islands, including visits served from Workers Cache. Static Assets serve prerendered pages outside the Gate, so those pages cannot declare limits.
- **A limit on the route: `.limit(Limit::brake(BINDING).per_client())` or `.per_route()`**, on `Page`, `Form`, `Api::post` and `Api::get`. The Gate applies it after the Origin check and the check of who may ask (`only_for`, `logged_in`, `cloudflare_access`), and for a POST after the checks of the body's size and type from the headers, before the body is read. A request over the limit gets 429 (plain text, no `Retry-After`: the binding says only whether a call passes) and the handler is not called. Several limits on one route are applied in the order written.
- **What the count is kept for is always written**; a `Limit::brake(…)` without it does not compile as a limit.
  - `per_client()`: the user's ID when logged in (at `cloudflare_access(…)`, the person's `subject()`), otherwise the connecting IP. The IP is read from `cf-connecting-ip`, which Cloudflare sets, and from no other header. Many people can share one IP, which is why this suits a loose brake and not a small number.
  - `per_route()`: one count for the route, whoever sends. It protects what the route feeds; one sender who uses it up stops everyone until the period ends.
  - At a route with a `{name}` in its path, a GET API (`Api::get(only_for([…], "/audio/{id}"), …)`) or a WebSocket route (`"/rooms/{room}/ws"`), both count for the route as the manifest writes it: `/audio/1` and `/audio/2` are counted together, and so are the handshakes into every room.
  - The key carries the method and the route, so two routes that use one binding do not share a count.
- **A call in the handler: `ctx.limit(BINDING, key).await?`**, for a key that is known only once the body is read, such as the account typed into a login form. It answers `Reject::TooManyRequests` (429) when the binding refuses. The key is used as written: two routes that call one binding with the same key share a count. It is on the context of a form and of an `Api::post`.
- **When the binding fails to answer, the request passes** and the error is logged. A brake is best effort; it does not close the form. A name that is not a Rate Limiting binding of the Worker is different: it is a mistake in the site (a misspelled plain name, say), and it answers 500 with the reason in the log, on a declared limit and in `ctx.limit` alike, so that a limit that was written is never silently off. The generated constants (`hermet::bindings!()`) cannot be misspelled.
- **Two bindings with the same namespace share their counts**, across Workers too. Give each binding its own namespace unless that is wanted. (`hermet dev` shares the counts of bindings with the same namespace and the same period.) The namespace, the limit and the period are checked when the configuration is evaluated.
- **Locally the count is exact**: `hermet dev` counts in memory (see [`hermet dev`](#development-workflow-with-or-without-wrangler)). A test of the site's own flow can rely on it; what Cloudflare lets pass is seen after deploying.

#### A number that holds (`Limit::exact`)

"At most 10 emails an hour" cannot be promised with the brake. `Limit::exact` counts in the site's own D1, and the number holds.

```rust
// The manifest: a brake against floods first, then the number that must hold
.form(Form::at("/signup", signup::receive)
    .limit(Limit::brake(bindings::BRAKE).per_client())
    .limit(Limit::exact(bindings::DB, 10, Per::Hour).per_route()))

// A handler: after the input is checked, just before the work the number is there to hold
pub async fn receive(ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
    let contact = /* … checked input; Reject::Invalid (422) uses none of the number … */;
    ctx.limit_exact(Limit::exact(bindings::DB, 20, Per::Hour), &to).await?; // 429 with Retry-After at the limit
    /* … send the email … */
}
```

```sql
-- db/migrations/DB/0002_hermet_limits.sql: the table of the count (hermet::LIMITS_TABLE_SQL), made by the site's migrations
CREATE TABLE hermet_limits (
  period INTEGER NOT NULL,
  window INTEGER NOT NULL,
  key TEXT NOT NULL,
  count INTEGER NOT NULL,
  PRIMARY KEY (period, window, key)
);
```

| | `Limit::brake` (Rate Limiting binding) | `Limit::exact` (D1) |
|---|---|---|
| Count | Approximate, per Cloudflare location | Exact |
| Window | 10 or 60 seconds | Any: `Per::Minute`, `Per::Hour`, `Per::Day`, `Per::Seconds(n)` |
| Cost | No storage | One write to D1 for each call that passes; a call at the limit writes nothing |
| At the limit | 429 | 429 with `Retry-After`, the seconds to the end of the window |
| When it cannot count | The request passes, and the error is logged | The request is refused with 503 |
| Job | Cut a flood before it reaches D1 and the handler | Hold "10 emails an hour" |

- **`Limit::exact(DB, limit, per)`**: at most `limit` calls with one key in each window, counted in the D1 database `DB` (the typed constant or a plain name). The statement that checks the count is the one that adds to it (`INSERT … ON CONFLICT DO UPDATE … WHERE count < limit RETURNING`), so two requests at once cannot both take the last place.
- **As a limit on the route**: `.limit(Limit::exact(…).per_client())` or `.per_route()`, on `Page`, `Form`, `Api::post` and `Api::get`, applied where a brake is (before the body is read) and in the order written. A request is counted once in each count: exact limits of one route that would share a count (the same database and window length, and both per client or both per route) are applied as one limit with the smallest number, at the place of the first. Write the brake first: a flood is then cut before it becomes a flood of reads and writes in D1. A number that must hold whatever the sender does is `per_route()`: a count per client is passed by changing the IP.
- **As a call in the handler**: `ctx.limit_exact(Limit::exact(…), key).await?`, on the context of a form and of an `Api::post`. Use it when the number is for work that happens only after the input is accepted: a request answered with 422 then uses none of it. The key is used as written; calls with the same database, window length and key share one count.
- **Windows are fixed.** `Per::Hour` is each hour of the clock (UTC, from :00), `Per::Day` each day from 00:00 UTC, `Per::Seconds(n)` each `n` seconds counted from the Unix epoch. Across the end of a window up to two windows' worth can pass in a short time: 10 just before the hour and 10 just after it.
- **The answer at the limit is 429 with `Retry-After`** (plain text, `Cache-Control: no-store`), the seconds to the end of the window; from the call it is `Reject::RetryAfter`.
- **When D1 does not answer, the request is refused**: 503 (`Reject::Unavailable` from the call), with the reason in the log. Letting it pass would do what the limit is there to stop. A missing table is such a failure: the log names `hermet::LIMITS_TABLE_SQL`.
- **Separate counts by source.** Hermet prefixes the key with its source before hashing it for D1. Route limits, email login and handler calls each have their own set of keys. The first deployment with this change starts active exact counts over once. No migration is needed.
- **The table is the site's to make**, in the migrations of that database (`db/migrations/<BINDING>/`, applied by `hermet d1 migrate` and by `hermet dev`). The statement is above and in `hermet::LIMITS_TABLE_SQL`. One table serves every exact limit of the database.
- **What the table holds**: one row per window and key that was used, with the SHA-256 of the key in place of the key (a key can be a user's ID, an IP address or a typed account). Rows of windows that are over are removed when a later call with the same window length is counted; the window just over is kept, for a request that read the clock before it ended.
- **Locally it is the same count**: `hermet dev` gives the local D1, with the migrations applied. `examples/contact` holds its 20 emails an hour with the call.

### Webhooks

A webhook is an entry point where another service (a payment provider, for example) reports events by POST. The sender is not a user, so it is authenticated by **signature**, not by Origin and session.

```rust
// Manifest. The secret is passed by the name of a Workers secret (hermet secret put STRIPE_WEBHOOK_SECRET)
.webhook(Webhook::at("/webhooks/stripe", Verify::stripe("STRIPE_WEBHOOK_SECRET"), billing::stripe))

pub async fn stripe(ctx: context::Webhook, body: WebhookBody) -> Result<(), Reject> {
    let e: Event = body.json()?;                       // 400 if it cannot be parsed. e.subscription_id is the subscription that changed
    let db = ctx.bindings().d1("USERS")?;
    if seen(&db, &e.id).await? { return Ok(()); }      // already processed: succeed without doing anything (the sender stops retrying)

    // 1. One at a time per subscription: take a lock for the subscription, with a random token and an expiry. If it is taken, return 429 (the sender retries later)
    let key = format!("sub:{}", e.subscription_id);
    let mine = random_token();
    let now = worker::Date::now().as_millis() as f64;
    let took = db.prepare("INSERT INTO webhook_locks (key, token, until) VALUES (?1, ?2, ?3) \
                           ON CONFLICT(key) DO UPDATE SET token = excluded.token, until = excluded.until \
                           WHERE webhook_locks.until < ?4")
        .bind(&[key.as_str().into(), mine.as_str().into(), (now + 30_000.0).into(), now.into()])?
        .run().await?.meta()?.and_then(|m| m.changes).unwrap_or(0);
    if took != 1 { return Err(Reject::TooManyRequests); }
    // The same event may have been processed while we waited for the lock. If so, release the lock and succeed
    if seen(&db, &e.id).await? {
        db.prepare("DELETE FROM webhook_locks WHERE key = ?1 AND token = ?2").bind(&[key.as_str().into(), mine.as_str().into()])?.run().await?;
        return Ok(());
    }

    // 2. Fetch the subscription's current state from the sender instead of trusting the event payload
    let sub = stripe_api::subscription(&ctx, &e.subscription_id).await?;    // your own call to the Stripe API

    // 3. If the token is still ours, commit the event record, the per-subscription state, and the lock release in one transaction
    let held = "EXISTS (SELECT 1 FROM webhook_locks WHERE key = ?1 AND token = ?2)";
    let results = db.batch(vec![
        db.prepare(format!("INSERT INTO webhook_events (id, received_at) SELECT ?3, ?4 WHERE {held}"))
            .bind(&[key.as_str().into(), mine.as_str().into(), e.id.as_str().into(), now.into()])?,
        db.prepare(format!("INSERT INTO subscriptions (subscription_id, user_id, status, updated_at) SELECT ?3, ?4, ?5, ?6 WHERE {held} \
                            ON CONFLICT(subscription_id) DO UPDATE SET status = excluded.status, updated_at = excluded.updated_at"))
            .bind(&[key.as_str().into(), mine.as_str().into(), sub.id.as_str().into(), sub.user_id.as_str().into(), sub.status.as_str().into(), now.into()])?,
        db.prepare("DELETE FROM webhook_locks WHERE key = ?1 AND token = ?2").bind(&[key.as_str().into(), mine.as_str().into()])?,
    ]).await?;
    // If the lock expired and another run took it, nothing was written. The retry will try again
    if results[0].meta()?.and_then(|m| m.changes) != Some(1) { return Err(Reject::TooManyRequests); }
    Ok(())                                              // 200 (no body)
}
```

Entitlements are decided **at read time, from the user's active subscriptions**, not at write time (with several subscriptions, any one active subscription grants access).

```sql
SELECT EXISTS (SELECT 1 FROM subscriptions WHERE user_id = ?1 AND status IN ('active', 'trialing')) AS active
```

- The handler is called only **after the signature is verified**. Site code cannot skip this. You choose one of two verification schemes that Hermet provides (you cannot write your own).
  - `Verify::stripe(secret)`: `Stripe-Signature: t=timestamp,v1=signature`. Requests whose timestamp is more than 5 minutes from now are rejected.
  - `Verify::hmac_sha256(header, secret)`: the header carries the HMAC-SHA256 of the body (hex or Base64, optionally prefixed with `sha256=`). There is no timestamp, so this does not prevent replay attacks.
  - `.or(secret)` also accepts an old secret while you rotate. **The first secret is required**: if it is not configured, every request is rejected with 500 and logged (so that a missing new secret is not masked by the old one). List the new secret first and put the old one in `.or`. The `.or` secret may be absent.
- **Site code cannot read signing secrets (the secret names given to `Verify`, including `.or`).** Passing one to `secret()`, `var()`, and so on of `Bindings` is rejected (in ordinary handlers, middleware, scheduled jobs, and the webhook handler itself). Only Hermet reads them, when verifying a signature. `Bindings` protects the names registered in the `App` passed to each entrypoint, so pass the same `manifest::app()` to both the fetch and scheduled entrypoints (a different `App` without the webhook registered would let its `Bindings` read them). The protection is by name: if you store the same value in a secret with another name, that one is readable. The `worker::Env` received by the `#[event(fetch)]` entrypoint is outside Hermet, so do not read secrets there.
- Responses are status codes only: 200 on success, 400 if the signature fails (the reason is logged, not returned), and 500 for `Reject::Internal` (the sender retries). If the secret is not configured, everything is rejected with 500.
- POST only, at a fixed path. The body is limited to 1 MiB (413 beyond that).
- A request from a browser (one with `Sec-Fetch-Site`) gets 403 even with a valid signature. `Origin` alone is not grounds for rejection.
- The handler receives `context::Webhook` (the site's D1 and KV through `bindings()`, reads through `shared()`, `purge`, `email`, `queue`, `ai`, `room` and `revoke_user`) and the verified raw body (`WebhookBody`). It receives no session or cookies.
- **The same event arrives more than once** (a sender retries whenever it cannot tell whether delivery succeeded). As in the example above, commit the event-ID record and the data update in the same D1 transaction (`batch`). If you record the ID first and the following update fails, the retry is discarded as "already processed". Keep the records longer than the sender's retry window (Stripe: up to 3 days automatically, up to 30 days for manual resends).
- **Notifications for the same subscription can also arrive concurrently.** If another notification slips in between fetching the current state and writing it, the older state fetched first gets written last (for example, "paid", fetched before a cancellation, overwrites "canceled", written after it). Both events are recorded, so a retry does not fix it. As in the example above, process **one notification per subscription at a time**: keep a per-subscription lock in D1 (random token plus expiry) and return 429 if it is taken, so the sender retries. Make every write conditional on "the token is still ours"; if the lock expired and another run took it, write nothing and return 429. The lock expiry must be longer than the timeout of your call to the sender. Different subscriptions may be processed concurrently. After taking the lock, check "already processed?" again (so that when the same event arrives concurrently, the second run does not fail trying to insert an ID that is already recorded).
- **Keep state per subscription and decide entitlements at read time.** When one user has several subscription IDs (after re-subscribing, for example), a single status row per user lets a late cancellation of the old subscription wipe out the entitlement of the new one (both events are recorded, so a retry does not fix it). A per-user lock does not help either if the old subscription's notification simply arrives later. `src/api/billing.rs` and `tests/webhook.mjs` in the law sample test interleaving, lock expiry, and re-subscription (and reproduce the stale state both without one-at-a-time processing and with a single row per user).
- **Different events can arrive out of order.** The reliable approach is to treat an event as a signal that something changed and **fetch the current state from the sender** before writing (as in the example above; recommended for Stripe). Comparing event timestamps and writing only the newer one works only when timestamps never collide (a sequence number or sufficiently fine-grained time). Stripe's `created` is in whole seconds, so for two events in the same second you cannot tell which is later, and the one that arrives second is lost (its ID is recorded, so a retry does not fix it).

### APIs for programs (`ProgramApi`)

`Api::post` is for JavaScript on the site's own pages. A `ProgramApi` is a POST API for programs outside the browser: a command line tool, another server, an agent. The manifest says who may call it, which request headers the handler reads, which status codes it answers with, and how large the body may be.

```rust
// Manifest
.program_api(
    ProgramApi::at("/api/jobs", Callers::checked(jobs::customer), jobs::add)
        .reads_headers(["idempotency-key"])
        .answers([202, 400])
        .body_limit(BodyLimit::kib(256))
        .limit(Limit::brake(BRAKE).per_client()),
)

pub struct Customer { id: String }

// Who sent this token? None is a 401
pub async fn customer(ctx: context::CallerCheck, key: BearerToken) -> Result<Option<Customer>, Reject> {
    // The table holds the SHA-256 of each key, and not the key
    let find = ctx.bindings().d1(DB)?.prepare("SELECT customer FROM api_keys WHERE hash = ?1").bind(&[key.sha256().into()])?;
    Ok(find.first::<String>(Some("customer")).await?.map(|id| Customer { id }))
}

pub async fn add(ctx: context::ProgramApi<Customer>, body: ApiBody) -> Result<Answer, Reject> {
    let Ok(job) = body.json::<Job>() else {
        return Ok(Answer::json(400, &Problem { error: "the body is not a job" }));   // an error with a body of your own
    };
    let key = ctx.header("idempotency-key")?;      // Option<&str>
    // … store the job for ctx.caller() …
    Ok(Answer::empty(202))                         // a status code alone
}
```

- **Who may call it is the second argument**, and there is no form without one:

  | Written | Who may call it | `ctx.caller()` |
  |---|---|---|
  | `Callers::bearer("JOBS_TOKEN")` | Who sends the token in this Workers secret (`hermet secret put JOBS_TOKEN`: a long random value) | `&()` |
  | `Callers::checked(jobs::customer)` | Whom your function finds for the token | What the function returned |
  | `Callers::anyone()` | Any program. Give such a route a limit | `&()` |

  The token is sent as `Authorization: Bearer <token>`. Without one, or with a wrong one, the answer is 401 with `WWW-Authenticate: Bearer …`, before anything about the body is looked at.
- **`Callers::bearer`**: Hermet compares the token, in a time that does not depend on it, and your code cannot read the secret (`bindings().secret("JOBS_TOKEN")` is refused, as for a webhook's signing secret). `.or("OLD_TOKEN")` also accepts an old token while you change it. The first secret is required: while it is missing or empty, every request gets 500. The second may be absent.
- **`Callers::checked`**: which tokens are right is your code's to say, so a function that returns `Some` for every token opens the route to everyone. It receives `context::CallerCheck` (`bindings()` and `shared()`) and a `BearerToken`. Keep `token.sha256()` of a long random key, not the key. `{:?}` does not print the token. For a token another service issued (a JWT), check its signature, issuer, audience and times.
- **A browser is refused with 403**, with a right token too: a request with `Sec-Fetch-Site`, or with an `Origin` that is not the site's. There are no CORS headers. A page of the site calls `Api::post`.
- **Request headers**: `ctx.header(name)` reads a header that `.reads_headers([…])` names. Another name is an error (500, with the reason in the log). `Authorization`, `Proxy-Authorization`, `Cookie` and the `Cf-Access-…` headers cannot be named.
- **Status codes**: `.answers([…])` lists every status code the handler answers with. Without it, that is 200 alone. The codes are 200, 201, 202, 204 and those from 400 to 599. The handler returns `Answer::json(status, &value)` or `Answer::empty(status)`. An answer with a status code that is not listed is a 500, with the reason in the log. The handler has run by then.
- **What Hermet refuses, and `Err(Reject::…)` from the handler, is a status code without a body**: 401, 403, 405, 413, 415, 429 (with `Retry-After` from an exact limit), 500, 503. These need not be listed.
- **The body** is `application/json` (415 for another type) of at most 64 KiB. `.body_limit(BodyLimit::kib(256))` or `BodyLimit::mib(1)` sets another limit, up to 4 MiB, since the whole body is held in memory. A larger one gets 413, and the rest is not read.
- **`.limit(…)`** is applied after the caller is let in and before the body is read. A client is one token; at `Callers::anyone()` it is the connecting IP. For a quota per customer who has several tokens, call `ctx.limit_exact(…, &customer.id)`.
- Answers carry `Cache-Control: no-store` and `X-Content-Type-Options: nosniff`. The handler does not set headers or cookies.
- The handler receives `context::ProgramApi`: `caller()`, `header(…)`, `limit(…)`, `limit_exact(…)`, and what a webhook's has (`bindings()`, `shared()`, `purge`, `email`, `queue`, `ai`, `room` and `revoke_user`). There is no session and no cookie.
- POST only, at a fixed path (send IDs in the body).
- **Not supported**: a service token of Cloudflare Access as the caller, and a streamed answer.

[`examples/programs`](examples/programs/README.md) has a JSON API with a key per customer, a route with one token, and a small server for the Model Context Protocol.

### Middleware

Middleware runs first in the Gate, before the App. A site works without any. It has no way to produce a body (HTML), so that no content can be served without going through the manifest.

```rust
// src/lib.rs
hermet::gate_with(hermet::cached_middleware!(middleware::middleware), hermet::cached_app!(manifest::app), req, env, ctx).await

// src/middleware.rs
pub fn middleware() -> Middleware {
    Middleware::new()
        .before(block_scanners)     // returns Flow::Next / Flow::Deny(Status) / Flow::Redirect(LocalUrl) / Flow::RedirectExternal(ExternalUrl)
        .after(security_headers)    // returns the headers to add (ExtraHeaders)
}

async fn block_scanners(req: Incoming, _env: Bindings) -> Result<Flow> {
    if req.path().ends_with(".php") { return Ok(Flow::Deny(Status::NotFound)); }
    Ok(Flow::Next)
}

async fn security_headers(_req: Incoming) -> Result<ExtraHeaders> {
    let mut headers = ExtraHeaders::new();
    headers.add("permissions-policy", "camera=()")?;   // only headers on the allowlist can be added
    Ok(headers)
}
```

Redirecting to a fixed destination can also be done in middleware. You do not need a page or template just to redirect.

```rust
// Send visitors who open the top page to the product list (GET and HEAD only)
async fn home(req: Incoming, _env: Bindings) -> Result<Flow> {
    if req.path() == "/" && matches!(req.method(), "GET" | "HEAD") {
        return Ok(Flow::Redirect(LocalUrl::new("/products").unwrap()));   // 302
    }
    Ok(Flow::Next)
}
```

`Flow::Redirect` returns 302 for GET and HEAD (permanent redirects, 301 and 308, are not available). `before` functions run in the order written, so put anything that must take effect first, such as a maintenance redirect, earlier.

- The destination of `Flow::Redirect` must be a same-site path (`LocalUrl`). To redirect to another site, use `Flow::RedirectExternal(ExternalUrl)`; the status code is chosen the same way. When it answers a form submission with 303, it redirects only to destinations declared in `form_redirects`, as `Redirect::external` does (500 if undeclared). A 302 for GET or HEAD is not checked against the list (it cannot be told apart from following a link). However, **when a GET form (`<form method="get">`) is redirected to another site, the browser's CSP `form-action` still applies**. Declare the destination in `form_redirects` in that case too (without it, Hermet returns the 302 but the browser blocks it).
- When a request is denied, Hermet decides the body. For a screen you want to show (maintenance, for example), declare it as a page in the manifest and send visitors there with `Flow::Redirect`.
- `Flow::Redirect` returns 302 for GET and HEAD and 303 for form submissions. For writes that are not navigations, such as `fetch()` or API calls, it returns 503 instead of redirecting (so that the destination's HTML is not mistaken for success).
- On the way out, middleware does not receive the response. It cannot replace it or change headers that Hermet set.
- The headers you can add are fixed by an allowlist: `Permissions-Policy`, `Strict-Transport-Security`, `Cross-Origin-Opener-Policy`, `Cross-Origin-Resource-Policy`, `X-Frame-Options`, `Server-Timing`, `Reporting-Endpoints`, `NEL`, `X-Robots-Tag`, and site-specific headers starting with `x-`. Headers related to CORS or caching cannot be added.

### D1 migrations (`hermet d1 migrate`)

`hermet d1 migrate <BINDING>` applies numbered SQL files to a D1 database that already exists, through the Cloudflare API (no Wrangler, no Node.js). The database is the one `cloudflare.rs` binds to `<BINDING>` in the mode (`--mode`, `default` without it), or the one for [Previews](#storage-for-previews) (`--preview`); creating it is not Hermet's (do it once, in the dashboard or with the API).

```sh
CLOUDFLARE_API_TOKEN=… hermet d1 migrate DB --plan      # the database it resolves to, and the files not applied yet; writes nothing
CLOUDFLARE_API_TOKEN=… hermet d1 migrate DB             # applies db/migrations/DB/*.sql that are not applied yet
```

- Files are `db/migrations/<BINDING>/NNNN_name.sql` (`--from <folder>` for another folder): four digits or more, `_`, then lowercase letters, digits, `_` and `-`, applied in number order. Another `.sql` name in the folder, or two files with one number, stops before any API call.
- Each file is sent as one D1 batch of two elements, its SQL and its record in the table `hermet_d1_migrations` (name, SHA-256, time). D1 applies a batch together or not at all, so a file that fails leaves neither the change nor the record, and the files after it are not sent (checked on a real D1: a failing statement in the file, a failing record, and a file ending in an unclosed `/*` all leave nothing). After each file the record is read back.
- D1 also refuses a file whose text after its last `;` is only a comment ("SQL code did not contain a statement"); nothing is applied. Put closing comments before the last statement.
- If the answer to a batch is an error or never arrives, the history is read again: the file's name and SHA-256 there mean it was applied. No record means it was not applied only when D1 answered and refused it. With no answer (or a 5xx, or an answer that is not D1's), D1 may still be applying it, so the result is unknown, as it is when the history cannot be read: the command says so and stops, and `--plan` tells later (a record that shows up means it was applied).
- A file already recorded is skipped. If its content changed since, the command stops before writing anything: put the change in a new numbered file instead of editing an applied one.
- A file not applied yet whose number is below an applied file's stops the command before writing anything (also with `--plan`): here it would run after that file, in a new database before it. Give it a number after the last file. This happens when a branch with `0002` is merged after `0003` was applied.
- `--plan` (also `--dry-run`) writes nothing, not even the history table.
- `--check` is `--plan` with an exit status: 1 while a file is not applied yet, 0 when none is. A deploy job runs it before `hermet deploy` and stops, so that a Worker is not deployed before the table it reads exists (`deploy-knowledge-base.yml`, `deploy-status.yml`). It writes nothing: applying stays a decision someone makes. A migration that must follow the deploy (one that drops a table the Worker deployed now still uses) is the exception: those workflows have an input to pass over the check.
- A local-only D1 ID (one that is not a UUID, such as a `local-checks` mode's) is refused before any API call. The checks are those of `hermet check --deploy` for the mode.
- A database that already has Wrangler's history (`d1_migrations`) and not Hermet's is refused by the ordinary command and by `--check`: its files would run twice. `--mark-applied` (next item) is the way onto it.
- **A database whose tables were made some other way** (by hand, with `wrangler d1 execute`) from the same SQL: `hermet d1 migrate <BINDING> --mark-applied` records the files as applied **without running them**. Before it writes a record it compares every `CREATE TABLE` and `CREATE INDEX` of the files with the database's own definitions (`sqlite_master`; whitespace outside quotes, comments, `IF NOT EXISTS` and quotes around the name are not differences, anything else is: a default `'a, b'` is not `'a,b'`). A table that refers to a table or a column that a later statement renames is compared with those names as the rename leaves them, because SQLite rewrites its `REFERENCES` (`REFERENCES authors(id)` becomes `REFERENCES "people"(id)`; a rename away and back leaves the name in quotes). A view, a trigger and a virtual table (`CREATE VIEW`, `CREATE TRIGGER`, `CREATE VIRTUAL TABLE`) are looked for by name, as what they are (a trigger goes with the table or view it is on); their text is not compared, so one dropped and made again with another text is not told apart. One that is missing or different stops everything, and nothing is written. The database is compared as it is now, which is what all the files leave. Every file is compared, the ones recorded already too: what a later file does to a table is checked from the file that made it. What a later statement drops (a table, an index, the indexes of a dropped table) must be gone, and so must every name a table had before a rename, unless a later statement makes the name again. A table that a later statement alters must still be in the database, under its last name if it was renamed, with each column the later statements add or rename to and without each column they drop; only its definition is not compared (a table that is only renamed is compared under its new name; an index whose table or column is renamed is looked for, not compared, because SQLite rewrites it). So a database on which the files were only partly run gets nothing recorded: the test runs the comparison against what a real SQLite holds after every prefix of 42 sets of files, the samples' own among them. A `DROP` of something no file makes (a table made by hand) is checked too: it must be gone. What is not checked, and is reported so: the rows a file inserts or changes, and an `ALTER` of a table that no file makes. These changes need to be checked separately before using `--mark-applied`. `--mark-applied --plan` shows the comparison and writes nothing (`--check` with `--mark-applied` is refused). It is also the way onto a database that has Wrangler's migration history (`d1_migrations`) and none of Hermet's, where the ordinary command and `--check` stop: nothing is run, and Wrangler's table is left as it is. The shop and the law sample were brought over this way (their tables predate `hermet d1 migrate`).
- The token needs D1 edit permission. The account is chosen as for `hermet deploy`.
- `examples/status`, `examples/knowledge-base`, `examples/shop` and `examples/law` keep their tables this way (`db/migrations/<BINDING>/`), and their deploy workflows run `--check` first.

#### Storage for Previews

[`hermet preview`](#hermet-preview) runs a branch's code on production's Worker name, with an address of its own. Give Previews storage of their own in `cloudflare.rs`:

```rust
pub fn site() -> Site {
    Site::new(default).preview(preview)
}

fn preview(_: &Ctx) -> Result<Preview, ConfigError> {
    Ok(Preview::new().env(DB, bindings::d1().id("…").name("my-site-preview-db")))
}
```

Their databases must exist. `hermet preview` applies no migration to them. Do that first:

```sh
CLOUDFLARE_API_TOKEN=… hermet d1 migrate DB --preview --plan   # the database for Previews, and the files not applied yet; writes nothing
CLOUDFLARE_API_TOKEN=… hermet d1 migrate DB --preview          # applies them
```

- `Preview::new()` takes what production has of these, under the same names: D1, KV, R2, queues to send to, Rate Limiting, email (`send_email`), and the values of `bindings::text` and `bindings::json`. All of them are needed: nothing is taken from production silently. A site that has none of these needs no `.preview(…)`.
- The rest is production's (the configuration of the `default` mode): the account, the Worker's name, the compatibility date and flags, the base path, Durable Object classes, and the bindings to Workers AI, Images and the public files. Naming one of these bindings in `Preview` does not compile. Scheduled jobs, queues to receive from, routes and domains are left out.
- **Nothing that Previews name may be production's.** The comparison is across binding names: a D1 database or KV namespace with the same ID, an R2 bucket with the same name and jurisdiction, a queue that production sends to, receives from or uses as a dead letter queue, and a Rate Limiting namespace. The error is `config.preview_invalid`.
- `hermet check` evaluates the configuration for Previews with the modes, and calls no API. If it cannot be evaluated only because an environment variable is not set, that is a warning (`config.preview_skipped`). `hermet check --mode <name>`, `hermet build`, `hermet dev` and `hermet deploy` do not evaluate it. It is evaluated after `default`, so the environment variables that `default` requires are needed too.
- `hermet preview` and `hermet d1 migrate <BINDING> --preview` also ask Cloudflare what production has now, because a branch may have changed production's part of `cloudflare.rs`. They read every version in the current deployment, for the kinds of storage in question. If one of them has the same storage, under any binding name, or if this cannot be read, the command stops before it reads or writes the database (also with `--plan`, `--check` and `--mark-applied`), and before `hermet preview` sends anything. For a queue, `hermet preview` also reads which queues the deployed Worker receives from and where its failed messages go. If Cloudflare's answer leaves out the consumers of any queue of the account, or a part that this needs, it stops. If Cloudflare says that the Worker does not exist or was never deployed, only the comparison within `cloudflare.rs` is made.
- What is not compared: storage that production reaches in another way (a token in a secret, another Worker), and what versions outside the current deployment have. An email that a Preview sends is really sent: restrict its destinations (`.allowed_destination_addresses([…])`).
- For this, `hermet d1 migrate` needs the token permission `Workers Scripts: Read` in addition to D1 edit permission. Without `--preview`, no such call is made and the permission is not needed. `--preview` and `--mode` cannot be used together.

### Scheduled jobs and the purge queue

`hermet::scheduled`, called from the site's `#[event(scheduled)]`, does three things at each run: it runs the site's job (`App::cron`, when there is one), removes the login requests that expired (on a site with `App::email_login`; see [Logging in with a code sent by email](#logging-in-with-a-code-sent-by-email)), and purges what is in the purge queue.

With `App::purge_queue` declared, a purge that is rate-limited goes into a queue (`PurgeOutcome::Queued`) and a scheduled job purges it later. The queue is the table `hermet_purge_queue` in the D1 named there, so external import tools can also record what to purge in the same transaction as their data update. A queue entry is deleted only after the purge has been accepted.

```rust
// src/lib.rs
#[event(scheduled)]
async fn scheduled(_event: ScheduledEvent, env: Env, ctx: ScheduleContext) {
    if let Err(e) = hermet::scheduled(hermet::cached_app!(manifest::app), env, ctx).await { console_error!("{e}"); }
}

// src/manifest.rs
App::new(hermet::generated!())
    .shared_d1("DB")
    .purge_queue("DB")
    .cron(|ctx| async move {   // import data from outside, and so on (a function takes ctx: context::Cron)
        ctx.shared_d1("DB")?.prepare("UPDATE …").run().await?;
        ctx.purge_later(&[Purge::Tag("catalog".into())]).await
    })
```

The job has `ctx.purge_later` and no `ctx.purge`: it records what to purge, and the same run purges it after the job. It writes a shared-data KV as it writes the D1: `ctx.shared_kv("NOTICES")?` is the `KvStore` (only for a KV declared with `App::shared_kv`). In production a value written to KV can take a while to be read everywhere, so a purge right after the write may store the old value again (see Shared data).

```sql
-- An external tool: in the same transaction as the data update
INSERT INTO hermet_purge_queue (kind, value) VALUES ('page', '/products/1');   -- kind is page, tag, prefix, or everything (value empty)
```

Add the cron to the mode's Worker in `cloudflare.rs`: `Worker::new("my-site").triggers([triggers::scheduled("* * * * *")])`.

### Mistakes the build catches

The build fails on mistakes like these:

- A misspelled template field, a string in `href`, `onclick`, interpolation into an unquoted attribute value
- A tag inside an HTML comment, a hand-written `impl Template`
- A page without `.cache()`
- Adding the Request to Load's arguments, or reading the member type (`ctx.member()`) in a page that is the same for everyone
- `.until_deploy()` on a page whose Load can read `Shared`
- A `load` passed to `Page::at` that takes something other than one context of a page (`load()` without arguments is one too), or a `load` or `PageBody` whose view is not a whole document (a fragment without the site's layout, or a `load` returning `Markup`); `.map(f)` or `.layout(f)` whose `f` does not return a whole document; a hand-written `impl DocumentTemplate` or `impl EmbeddableTemplate`, or a site's `impl PageDocument`; `Markup::of`, `Markup::each` or a Server Island's render function given a template with a `data-island` placeholder (or a whole document); a template with a `data-island` placeholder and no `islands { … }`; a placeholder inside another; the page's HTML (`PageMarkup`) inside a placeholder or in a fragment
- `hermet::html!` on a file with a `{field}` or a Server Island placeholder (it takes no value and wires no Island: write a type and a `load`), or on a fragment without `.layout(f)`
- In a template's `islands { … }`: a name with no `data-island` outside `<template>`, a placeholder with no entry, a placeholder or a name written twice, an entry that is not a function's path, a function of the wrong type; a page and its layout with the same placeholder name (all of them `hermet check --full`)
- A CSP header larger than 8 KB (there is one CSP for the whole site; hashes for other pages are allowed on every page, also when a page's `<head>` leaves out the scripts it does not use)
- `<script>` in a page's HTML (`src/pages/`), more than one `<script>` in a component, HTML outside `src/pages/` and `src/components/`, an old role suffix in a file name, a template that is not a `.html` file, and two components whose `<script>` would be served under the same name
- APIs that build HTML from strings in Client Island JS (`innerHTML`, `outerHTML`, `insertAdjacentHTML`, `setHTMLUnsafe`, `DOMParser`, `document.write`, `eval`, and so on). This is a plain text search (`eval(` and `Function(` count only as those names, not as the end of a longer one such as `isFunction(`), so it also triggers on comments and can be evaded by writing the code differently. The real defense is Trusted Types in the CSP
- A static `import` or `export … from` in a module, or in a Client Island's `<script>` on a site that has modules (`module.static_import`, `html.client_import`: Safari would stop the imported file); in `src/modules/`, anything that is not a `.js` file directly in the folder (a symbolic link included, and the folder itself being one), a name that is not lowercase letters, digits, `-` and `_`, and the name of a Client Island's file
- On a Client Island's `<script>` (`html.client_load`): a `load` that is not `hover`, `visible` or `media` with a media query, `load` without `for`, a `for` that is not a list of custom element names, `for` or `load` written more than once, an element named by two scripts, and `for` or `load` with Client Island bundling
- `disable_ctx_exports` in `compatibility_flags`, or a compatibility date before 2025-11-17 (checked for every mode)
- Two bindings (D1, KV, R2) in the same mode that point to the same storage. Hermet's protections (what a Load may read, the session KV, webhook secrets) are keyed by binding name, so an alias would bypass them. What is caught is **an alias within one mode that can be determined from the configuration**.
- A value in `form_redirects` that is not an HTTPS origin
- `hermet::asset_url!` or `url("…")` for a file that is not in `assets/`, that is a symbolic link, or whose kind or name is not allowed; `hermet::asset_url!` on a site that has a `static/` directory
- In `public/`: a kind that is not allowed (HTML, JS, CSS, a file without an extension), an uppercase extension, a symbolic link, a file under `assets/`, `static/` or `__hermet/`, a path starting with `_worker.js`, more than 30 files
- A binding name that is a different kind (D1, KV, R2) in different modes (`config.bindings_differ`)
- The configuration for Previews (`Site::preview`, without `--mode`): a binding that production has and it does not give, or the other way round; storage, a queue or a Rate Limiting namespace that production has too (`config.preview_invalid`; see [storage for Previews](#storage-for-previews))
- A `fetch("/…")` in the site's JavaScript when the mode has a base path: a warning (`base_path.fetch`), since the request goes to the other site of the host ([a whole site under a path](#a-whole-site-under-a-path-base_path))
- Routes in `cloudflare.rs` (every mode): a pattern that is not a host name and a path, with a `*` anywhere but at the end; a pattern written twice, or both added and detached; a host in `shared_session_hosts` that no route has. With `--deploy`, a site with sessions and a route whose host is not in `shared_session_hosts` (`deploy.route_sessions`)
- Queues in `cloudflare.rs` (every mode): a binding that sends or a consumer without the name of its queue; a consumer name that cannot be a Rust constant, is used twice, or is also a binding's name; two consumers on one queue; a queue that is both received from and declared as detached (`triggers::queue_detached`), or declared as detached twice; a dead letter queue that is the consumer's own queue, or dead letter queues that lead back to it through the other consumers (a ring); `max_batch_size` outside 1 to 100, `max_batch_timeout` outside 0 to 60, `max_retries` outside 0 to 100, `max_concurrency` outside 1 to 250, `retry_delay` outside 0 to 86400; a queue's setting on `triggers::scheduled(…)` or `triggers::queue_detached(…)`; modes that do not declare the same consumers (`config.bindings_differ`)
- Sending to a queue from a page's `load`, a Server Island or `Api::get` (what they receive has no `queue`: the code does not compile)
- A second Workers AI binding or a second Images binding in one mode (a Worker has one of each at Cloudflare)
- An image route without widths, with widths that are not in ascending order, or without a cache (the code does not compile); one on an R2 bucket without a location in `App::shared_r2` (the manifest stops)
- Calling a model of Workers AI from a page's `load`, a Server Island or `Api::get` (what they receive has no `ai`: the code does not compile)
- Sending a queue another type than `hermet::bindings!` says it carries, or a consumer that takes another type, and a queue whose type is not said (the code does not compile)
- A consumer that is a closure which captures something (`App::consumer` takes a function, or a closure that captures nothing: the code does not compile)
- Durable Objects in `cloudflare.rs` (every mode): a binding without its class (`.export_name(…)`), or one that names a class the mode does not declare with a storage (not declared, declared deleted, or renamed); a class name that is not a Rust type's name, is `default` or `SharedRenderer`, or is declared twice; an entry with none or more than one of `.storage(…)`, `.renamed_to(…)` and `.deleted()`; a storage that is not `sqlite` or `legacy-kv`; a class renamed to itself, or to a name that is not declared with a storage; a class declared with a storage in one mode and not in another (`config.bindings_differ`)
- A Durable Object class that `cloudflare.rs` declares with a storage and the built Worker does not export, and one declared renamed or deleted that the built Worker still exports (`build.durable_object_export`: found by `hermet build`, `hermet dev` and `hermet deploy` after the Worker is built, before anything is sent)
- Calling a Durable Object from the `load` of a shared page (`Shared` has no `durable_object`: the code does not compile), or with a constant of another kind
- A binding or var named `HERMET_WORKER_VERSION`: it is the binding Hermet adds to every Worker (the Worker reads its version from it). `hermet secret put` refuses the name too, and so does `hermet dev` for a line of `.dev.vars`
- A binding or var whose name starts with `HERMET_SESSION_KEY_`: those are the names of the Worker's session keys, secrets that `hermet deploy` makes ([the session cookie and the session keys](#the-session-cookie-and-the-session-keys)). `hermet secret put` and a line of `.dev.vars` are refused such a name too
- With Client Island bundling enabled (`experimental-island-bundle`): a Client Island that does not parse as an ES module, `import`/`export` declarations, `import.meta`, or a leading `#!` line

The following mistakes are in the manifest, which the Worker builds when it starts. `hermet build`, and the builds inside `hermet deploy` and `hermet dev`, start the Worker they have just built once and stop on them, with the manifest's message (`build.manifest`), before the build record is written: see "`hermet build` starts the Worker it has built once" under [CLI](#cli-hermet-new-hermet-check-hermet-build-hermet-dev-hermet-deploy). `cargo build` and `hermet check --full` compile the code without running it, and pass them. A Worker built and deployed in another way stops at its first request: the request that builds the manifest returns 500 and the reason is logged. (A manifest that stopped is not kept, so the next request builds it again.)

- The same route shape declared twice (`/products/{id}` and `/products/{slug}` have the same shape; forms and APIs are both POST, so they are checked together)
- A page, form, or API under `/assets/` or `/__hermet/` (paths reserved by Hermet)
- An unreachable route or a broken `{param}`: a trailing `/` (other than `/` itself) or `//`, `?` or `#`, non-normalized spellings such as `%41` (the Gate redirects to the normalized path with 308, so the route is never reached), an unclosed `{` or `}`, an empty or duplicate `{param}` name
- `{param}` in the path of a form, an `Api::post`, a webhook or a `ProgramApi`, or of an `Api::get` with a path alone
- A route at the URL of a file in `public/`
- In a `ProgramApi`: a status code that cannot be declared, a request header that carries a credential, or a body limit over 4 MiB
- `.prerender()`, `.prerender_each(…)` or `.prerender_each_dated(…)` on a page with a Server Island, `only_for`, `cloudflare_access`, or `redirect_with`
- `.prerender()` on a path with a `{param}` (it needs the list of `.prerender_each(paths)`)
- A consumer registered twice in one manifest (`App::consumer`)
- `.keep_across_deploys(version)` on a page with `only_for` or `cloudflare_access`, on a page that is not cached with `Cache::Ttl` (`.until_deploy()`, `Cache::None`), or on one generated at build time

The files of a folder of Markdown (`App::markdown`) are checked by the render program too, during static generation: HTML in a file, a link to a heading or a file the folder does not have, a block at the top that cannot be read, a file without a title, a file that is not Markdown (other than `layout.html` and `style.css` at the folder's root), a control character, a footnote written twice, a linked directory, and two files for one URL fail the build, each with its path and, where it has one, its line. So do the two files at the folder's root: in `layout.html`, a value it does not have, a missing or repeated `{body}` or `{hermet:head}`, in its `<script>` what the `<script>` of a Client Island cannot have (and, in `for`, an element a Client Island of the site is for), in its `<style>` what the folder's `style.css` cannot have, and what the parser of the site's templates refuses; in `style.css`, `url(…)`, `@import`, `@charset`, `@namespace`, and brackets that are not balanced ([Pages from a folder of Markdown](#rendering-and-serving-html)). `hermet::markdown!` in a mode whose `cloudflare.rs` has no `Build::prerender()` does not compile, and the message names the declaration: in that mode, the folder would have no pages.

A date given with `.modified(date)` in `.prerender_each_dated(paths)` is checked by the render program, during static generation, and not by the Worker (the Worker does not carry the list or its dates). A date `<lastmod>` does not take (`2026-02-30`, a time without its seconds or its zone) fails the build, with the URL and the value.

On a site with languages, the URLs of `.prerender_each(paths)` are checked by the render program in the same way: a URL of a language the page is not in (`.only_in(…)`), and, on a site with a prefix on every language, a URL that names no language, fail the build, with the URL ([Serving a site in its languages](#serving-a-site-in-its-languages)).

The following mistakes are caught neither by the build nor by the manifest and fail only at run time:

- **Passing a `u64` or `i64` to D1's `bind`.** A Rust `u64` or `i64` becomes a BigInt when converted to a JS value. D1 does not accept BigInt, so the statement fails when executed (`D1_TYPE_ERROR: Type 'bigint' not supported`) and the handler returns 500 (this happened in the favorites feature of `examples/law`, which passed a timestamp in milliseconds). Convert to `f64`, or to an integer type no wider than `i32`/`u32`, before binding (`(worker::Date::now().as_millis() as f64).into()`). An `f64` represents integers exactly only up to 2^53; pass larger IDs as strings. This is workers-rs and D1 behavior, not Hermet's.
- **A queue the site receives from, without its handler.** `triggers::queue(NOTIFY)` in `cloudflare.rs` with no `.consumer(bindings::NOTIFY, …)` in the manifest, or a site without `#[event(queue)]` in `src/lib.rs`: no message of that queue is ever finished. Each one is retried and then moved to the dead letter queue, or dropped. The log says which (`the manifest has no App::consumer for this queue`), and `hermet dev` says it at the first delivery.
- **A queue the Worker receives from that `cloudflare.rs` does not name** (a `triggers::queue(…)` taken out without `triggers::queue_detached(…)`, or a consumer attached in the dashboard). `hermet deploy` stops before it sends anything and names the queue: write `triggers::queue(…)` to go on receiving from it, or `triggers::queue_detached(…)` to have the deploy remove the Worker from it. This is found at the deploy, not at the build, because it is read from the account. Not found: when the token cannot read the account's queues and the mode names none, the deploy goes on and its result says that this was not looked at.
- **A Durable Object class at Cloudflare that `cloudflare.rs` no longer names** (the struct and its `exports::durable_object(…)` taken out without `.deleted()`). Cloudflare refuses the upload and changes nothing; `hermet deploy` stops, names the class and says what to write. This is found at the deploy, not at the build, because it is read from the account.
- **A class in the code that `cloudflare.rs` does not declare.** The Worker exports it and nothing reaches it: a binding cannot name it (the build refuses that), and Cloudflare accepts the upload without a note.

## Testing and deploying

Tool setup, creating a minimal site, and the development workflow (with or without Wrangler) are covered in [Getting started](#getting-started) above.

### Tests

These are the tests for Hermet itself (this repository). Run them from the repository root. To test a site, run `cargo test` in the site's folder.

```sh
cargo test    # the parts of the crates that run natively (templates, escaping, Origin checks, fuzzing, and so on)
node scripts/check-deps.mjs   # dependency allowlist: no new crates end up in the Wasm (also runs in CI)
node scripts/check-get-deps.mjs   # GET entry-point types: sessions(), purge(), queue() and ai() cannot be called from context::ServerIsland, context::ApiGet, context::LoggedInApiGet or context::WebSocket, and the context of a page or of Api::get(shared(…), …) has no bindings(), session() or cookie() either; nor sessions() from context::Webhook, context::Queue, context::IncomingEmail and context::Cron; purge() is on the first three and purge_later() on the last; a consumer cannot be a closure that captures; what is sent to a queue and what its consumer reads are the type hermet::bindings! says (in a copy of examples/queue); durable_object() is not on Shared and takes a DurableObject constant only; what 0.13.0 had (.only_for(…) after an API, Download) does not compile and is told how it is written now (compiled for wasm32; also runs in CI)
```

To compare template parsing and escaping against how a browser (Chromium) parses the output:

```sh
HERMET_V11_CASES=100000 HERMET_V11_OUT=/tmp/v11.jsonl cargo test -p hermet --test v11_fuzz
node crates/hermet/tests/v11_browser.mjs /tmp/v11.jsonl   # requires Playwright
```

To check which image a browser chooses from a `srcset` that a template wrote:

```sh
HERMET_SRCSET_OUT=/tmp/srcset.json cargo test -p hermet --test srcset
node crates/hermet/tests/srcset_browser.mjs /tmp/srcset.json   # requires Playwright
```

### Samples

Each sample's README explains how to run, test, and deploy it. The tables below go from a feature to the code that implements it and to the check that shows it works, and say where that check runs, so you can pick one you can repeat:

- **CI, every push**: the `test` job of `.github/workflows/ci.yml`, when the workflow starts: a push that changes only documentation (`*.md`, such as this README) does not start it. `cargo test` there covers `crates/*` and the CLI.
- **CI, manual and PR**: the other jobs of the same workflow (`guide`, `samples`, `websocket`, `browser`, `generator`, `deploy_mock`), on manual runs (`workflow_dispatch`) and pull requests only (not on pushes, to save Actions minutes).
- **Deploy workflow**: `docs/ci-examples/deploy-<sample>.yml`, the manual workflow that sample is deployed with. It runs the sample's tests and build before deploying. It is kept in this repository as an example to copy and is not run from it ([docs/ci-examples](docs/ci-examples/README.md)).
- **Local**: by hand on your machine (`cargo test`, or Node.js and Playwright against `hermet dev` or `wrangler dev`). Browser tests of the shop and the law sample also take a deployed URL.
- **Production, by hand**: run once against the deployed Worker (dates are when it was done).

On every push, `crates/hermet-build/tests/config_rs.rs` also checks every sample's `cloudflare.rs` (the configuration each one deploys with).

#### `examples/shop`: a shop (product list, product pages, cart, members-only pages, offers by member type, login)

[examples/shop/README.md](examples/shop/README.md).

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| Builds as in production (templates pass the macro and build checks; Client Island JS in one bundle) | the whole site, `cloudflare.rs` | `hermet build` | CI, manual and PR; deploy workflow (`deploy-shop.yml`) |
| Product list and product pages from the `products` table of the shop's D1, cached | `src/catalog.rs`, `src/pages/product_list.rs`, `src/pages/product.rs`, `src/manifest.rs` | `tests/shop.mjs`, `tests/pages.mjs` | Local |
| Server Islands (header, cart count, recommendations, recently viewed), each once per page | `src/components/{header,cart,recommend,recent}.rs`, `islands { … }` in `src/components/mod.rs` | `tests/islands.mjs` | CI, manual and PR (`hermet dev` with local D1); local |
| The shop keeps the last six distinct products each shopper viewed and shows up to five other products, newest first. | `src/components/recent.rs`, `db/migrations/DB/0006_recent_views.sql` | `tests/islands.mjs` | CI, manual and PR (`hermet dev` with local D1) |
| Login attempts per IP, including signed-in shoppers | `src/lib.rs`, `cloudflare.rs` | [`check-sample-limits.mjs`](scripts/check-sample-limits.mjs) | CI, manual and PR (`hermet dev`) |
| Direct and context page loads in the local test Worker | `src/pages/direct_check.rs` | `tests/direct.mjs` | CI and local (`--mode local-checks`) |
| A slow Island shows "Could not load." and the rest of the page arrives | `src/pages/island_timeout.rs` | `tests/island-timeout.mjs` | Local (`--mode local-checks`) |
| Client Islands (quantity counter and contents, both in light DOM), CSP, Trusted Types | `src/components/counter.html`, `src/components/toc.html` | `tests/browser.mjs` | Local |
| Cart: forms (PRG), the JSON API, "Add to cart" without reloading, Origin checks, the body limit, HEAD | `src/api/cart.rs`, `src/components/buy.html`, `src/components/cart.html` | `tests/forms.mjs`, `tests/body-limit.mjs`, `tests/head.mjs` | CI, manual and PR (`tests/forms.mjs` in Chromium and `tests/body-limit.mjs`, on `hermet dev`); local |
| Login and sessions (forged cookies, ID rotation, logout, revoking, TTL, returning to the page) | `src/session.rs`, `src/api/auth.rs`, `src/pages/login.rs` | `tests/session.mjs`, `tests/session-race.mjs`, `tests/session-ttl.mjs`, `tests/relogin.mjs`, `tests/login-next.mjs` | CI, manual and PR (`tests/session-race.mjs` and `tests/session-ttl.mjs`, on `hermet dev`); local |
| Members-only pages (`only_for`) | `src/members.rs`, `src/pages/members.rs` | `tests/members.mjs` | Local |
| Shared HTML per member type (`per_member`), its caching and purge | `src/pages/offers.rs` | `tests/offers.mjs` | Production, by hand (caching and purge exist only there) |
| Cache purge from an admin form | `src/api/admin.rs` | `tests/pages.mjs` (in production, also a path containing `,`) | Local; production, by hand |
| Middleware (deny, add headers) and redirecting by preference (`redirect_with`) | `src/middleware.rs`, `src/api/settings.rs`, `src/pages/product_list.rs` | `tests/middleware.mjs`, `tests/redirect.mjs` | Local |

#### `examples/law`: a statute reader (shared data, favorites, audio, public text, webhooks, fonts)

[examples/law/README.md](examples/law/README.md).

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| Statute pages from the statute tables of the site's D1, cached with a TTL and tags | `src/laws.rs`, `src/pages/{law_list,law_index,article}.rs`, `src/manifest.rs` | `tests/law.mjs`, `tests/law-big.mjs` (the Civil Code) | Local |
| Server Islands (header, favorite, my favorites), each once per page, for a guest and a reader | `src/components/{header,favorite,my_favorites}.rs` | `tests/islands.mjs` | CI, manual and PR (`hermet dev` with local D1); local |
| Separate limits for login attempts per IP and changes to favorites per client | `src/lib.rs`, `src/manifest.rs`, `cloudflare.rs` | [`check-sample-limits.mjs`](scripts/check-sample-limits.mjs) | CI, manual and PR (`hermet dev`) |
| Favorites: a form, and a read-only GET API (`Api::get`) | `src/api/favorites.rs` | `tests/law.mjs`, `tests/api-get.mjs` | Local |
| Per-user files with Range (`Api::get(only_for(…), …)`) | `src/api/audio.rs` | `tests/audio.mjs`; `tests/audio-playback.mjs` (plays through real HTTPS) | Local; production, by hand |
| The same file for everyone from a shared R2 location (`Api::get(shared(…), …)`) | `src/api/audio.rs`, `shared_r2` in `src/manifest.rs` | `tests/audio-shared.mjs` | Local |
| Public text (`/robots.txt`, `/sitemap.xml`) | `src/feeds.rs` | `tests/text.mjs` | Local |
| Webhooks (`Webhook::at`, `Verify::stripe`) and entitlements decided at read time | `src/api/billing.rs` | `tests/webhook.mjs`, `tests/webhook-or-only.mjs` (build `--mode local-checks`); `tests/readme-sql.mjs` (the SQL of the example under [Webhooks](#webhooks) parses) | Local; `readme-sql.mjs` in CI (its own workflow, `readme-sql.yml`, which also runs when only this README changes) |
| Form redirects to another site (`form_redirects`, `Redirect::external`) | `src/api/auth.rs`, `[package.metadata.hermet]` in `Cargo.toml` | `tests/form-redirect.mjs` | Local |
| Fonts from `assets/` | `assets/fonts/` (`tools/fonts.sh`) | `tests/fonts.mjs`, `tests/fonts-timing.mjs` (measurement) | Local |

#### `examples/guide`: static generation, rendered natively

No README; `render/src/main.rs` and `docs/ci-examples/deploy-guide.yml` serve as the worked example.

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| Pages rendered at build time by the site's render program (Markdown bodies converted with fhl and given to the template through `hermet::built_html`), Service Worker, web app manifest | `render/src/main.rs`, `src/manifest.rs`, `content/`, `public/` | `cargo test -p hermet-guide-render`, `hermet check --deploy`, `hermet build`, `hermet-check-public`, `tests/dev.mjs` (the generated pages on `hermet dev`) | CI, manual and PR (`guide` job); deploy workflow (`deploy-guide.yml`) |
| A page with footnotes, converted by fhl: each number in the text leads to its note, and the note leads back. Headings in Japanese, with an emoji and in Devanagari: each link leads to its heading, inside the page and with the page's path (`hermet::rewrite_content_anchors`) | `content/guide/sample/footnotes.md`, `for_allowlist` in `render/src/main.rs` | `tests/footnotes.mjs` (Chromium, on `hermet dev`) | CI, manual and PR (`browser` job) |
| The Service Worker honors sign-in redirects and HTTP errors, uses saved pages when the network fails, and keeps the previous version if an update fails | `render/pwa/sw.js` | `tests/offline.mjs` (Chromium, on its own local server) | CI, manual and PR (`browser` job) |

#### `examples/min-form`: the smallest form site, the step after `hermet new`

[examples/min-form/README.md](examples/min-form/README.md).

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| Two pages registered with `Page::at(path, load)`, cached until the next deploy | `src/manifest.rs`, `src/pages/` | `hermet build`, `hermet-check-public` | CI, manual and PR; deploy workflow (`deploy-min-form.yml`) |
| The form's checks (blank, too long, at the limits) match the HTML's `maxlength` | `src/contact.rs`, `src/components/contact_form.html` | `cargo test -p hermet-min-form` (4 tests) | CI, manual and PR; deploy workflow |
| `Form::at`: 303 to `/thanks`, 403 for a POST from another site; the input is a type with rules (`#[derive(hermet::FormInput)]`); an input that is not accepted answers 422 with the contact page, the text and the reason under each field (`Reject::Invalid`, `FormState`), also without JS | `src/contact.rs`, `src/components/mod.rs`, `src/manifest.rs` | `tests/refused.mjs`; Playwright (Chromium, JS off and on) by hand | `hermet dev`: CI, local (2026-11-29; before, `wrangler dev`) |
| The review step (a Client Island), "Send" going through once, and Back from the back-forward cache (input kept, Review needed again) | `src/components/contact_form.html` | Playwright (Chromium) | Production, by hand (2026-11-28; Firefox and Safari not checked) |

#### `examples/contact`: a contact form that notifies the owner by email

[examples/contact/README.md](examples/contact/README.md). Not deployed as a demo: it sends to the address of whoever deploys it.

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| The email binding, restricted to the owner's address and the site's sender, and the D1 of the count | `cloudflare.rs` | `crates/hermet-build/tests/config_rs.rs` | CI, every push |
| The checks of the input, the email's text (the visitor's text in the body only), the migration that makes the table of the exact limit | `src/contact.rs` | `HERMET_MODE=local cargo test -p hermet-contact` (6 tests) | CI, manual and PR |
| `Deps::email`: an accepted input sends one email and answers 303; a refused input (422) and a POST from another site (403) send none | `src/contact.rs` | `tests/local.mjs` | CI, manual and PR (`hermet dev`, which keeps each email as a file) |
| `Deps::limit_exact`: 20 emails in each hour of the clock, counted in D1, then 429 with `Retry-After` and no email | `src/contact.rs`, `db/migrations/LIMITS/` | `tests/local.mjs` | CI, manual and PR |
| The brake at the form's entrance (`Form::limit`, `Limit::brake(BRAKE).per_client()`): past it, 429 without `Retry-After` before the body is read | `cloudflare.rs`, `src/manifest.rs` | `tests/local.mjs` | CI, manual and PR (`hermet dev`, which counts exactly) |

#### `examples/queue`: background jobs with Cloudflare Queues

[examples/queue/README.md](examples/queue/README.md). Not deployed as a demo. Its deploy and its flow were run against Cloudflare by hand (2026-12-09); CI checks the deploy against a mock of the API.

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| The binding that sends, the two consumers with their queues, retries and the dead letter queue, in both modes | `cloudflare.rs` | `crates/hermet-build/tests/config_rs.rs` | CI, every push |
| The form's choices and the labels of the states | `src/jobs.rs` | `HERMET_MODE=local cargo test -p hermet-queue` (3 tests) | CI, manual and PR |
| `Deps::queue`: the form adds the jobs, sends their numbers in one batch and answers 303 without waiting; a value the form does not have (400) and a POST from another site (403) add none | `src/jobs.rs` | `tests/e2e.rs` | CI, manual and PR (`hermet dev exec`, which keeps the queues in memory) |
| `App::consumer`: one batch with a job that succeeds and one that fails; the first is done after 1 delivery, only the second is delivered again (3 deliveries with `max_retries(2)`), then it is moved to the dead letter queue, where the second consumer marks it as given up | `src/jobs.rs`, `src/manifest.rs`, `src/lib.rs` | `tests/e2e.rs` | CI, manual and PR (`hermet dev exec`) |
| `hermet dev queue`: a message put in by hand is finished (exit status 0), or ends in the dead letter queue (1); a message that does not fit the consumer's type is retried and moved too; a name that is not a consumer and a message that is not JSON are refused | `crates/hermet-cli/src/dev/queue.js` | `tests/e2e.rs` | CI, manual and PR |
| `hermet deploy` for this sample: the queues are read first, the Worker is attached to both, it is removed from a queue only where `triggers::queue_detached` names it, and a missing queue, another Worker's consumer or a queue the Worker receives from that `cloudflare.rs` does not name stops the deploy before anything is sent; a site without queues is checked the same way | `crates/hermet-cli/src/deploy.rs` | `crates/hermet-cli/tests/deploy_mock.rs` | CI, manual and PR (a mock of the API). Run against Cloudflare by hand on 2026-12-09 |

#### `examples/inbox`: a site that receives email

[examples/inbox/README.md](examples/inbox/README.md). Not deployed, and not tried with real email.

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| `App::incoming_email`: a message is in R2 byte for byte, and a consumer runs afterwards | `src/inbox.rs`, `src/manifest.rs`, `src/lib.rs` | `tests/e2e.rs` | CI, manual and PR (`hermet dev exec`) |
| The same message again stores nothing a second time; one that failed half-way is finished by the next delivery; a message without a `Message-ID` is a new one each time | `src/inbox.rs`, `db/migrations/DB/` | `tests/e2e.rs` | CI, manual and PR |
| Another address is rejected for good with a reason; a message over the brake is a temporary failure and leaves no row | `src/inbox.rs` | `tests/e2e.rs` | CI, manual and PR |
| What the deploy says of the addresses, and that it asks Cloudflare nothing about them | `crates/hermet-cli/src/deploy.rs` | `crates/hermet-cli/tests/deploy_mock.rs` | A mock of the API |

#### `examples/summaries`: a model of Workers AI, called from a queue

[examples/summaries/README.md](examples/summaries/README.md). Not deployed. Its input was sent to the real model by hand (2026-12-30, through the REST API); CI answers from `dev/ai.json`.

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| The Workers AI binding, in both modes and in what a deploy sends | `cloudflare.rs` | `crates/hermet-build/tests/config_rs.rs` | CI, every push |
| What the model is sent and what is read from its answer | `src/summaries.rs` | `HERMET_MODE=local cargo test -p hermet-summaries` (4 tests) | CI, manual and PR |
| `Deps::ai` in a consumer: the form answers 303 without waiting, and the summary is saved and shown escaped | `src/summaries.rs`, `dev/ai.json` | `tests/e2e.rs` | CI, manual and PR (`hermet dev exec`) |
| A call that fails and an answer without text are tried 3 times, then the post is marked as given up; a message for a post that has its summary, or that another delivery holds, calls no model; a late answer does not replace a newer one | `src/summaries.rs`, `src/manifest.rs` | `tests/e2e.rs` | CI, manual and PR |
| The brake in front of the calls: past it, 429 | `cloudflare.rs`, `src/manifest.rs` | `tests/e2e.rs` | CI, manual and PR |

#### `examples/programs`: APIs for programs outside the browser

[examples/programs/README.md](examples/programs/README.md). Not deployed. The MCP server was not tried with a client of the protocol.

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| `ProgramApi`: who is let in (`Callers::checked`, `bearer` with `.or`, `anyone`), 403 for a browser, 405, 413 and 415, a limit per token | `src/manifest.rs`, `src/jobs.rs`, `src/status.rs` | `tests/local.mjs` | CI, manual and PR (`hermet dev`) |
| 202 without a body, errors as JSON, a request header, a body limit of 256 KiB | `src/jobs.rs` | `tests/local.mjs` | CI, manual and PR |
| A small MCP server: headers compared with the body, errors with 400 or 404 and a JSON-RPC body | `src/mcp.rs` | `tests/local.mjs` | CI, manual and PR |

#### `examples/upload`: a form with a file, stored in R2

[examples/upload/README.md](examples/upload/README.md). Not deployed.

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| `Form::upload`: a file of up to 10 MiB reaches R2 as it was sent, and the site shows it | `src/manifest.rs`, `src/photos.rs` | `tests/local.mjs` | CI, manual and PR (`hermet dev`) |
| What is refused leaves nothing in R2: no file, a file over the limit, a refused field, a field after the file, a body that breaks off, a row that D1 refuses after the file was stored | `src/photos.rs` | `tests/local.mjs` | CI, manual and PR |
| Refused before the body is read: a POST from another site (403), another content type (415), past the brake (429) | `src/manifest.rs` | `tests/local.mjs` | CI, manual and PR |

#### `examples/images`: images at several widths

[examples/images/README.md](examples/images/README.md). Not deployed. `hermet dev` does not resize: the widths and formats were checked on Cloudflare by hand (2027-01-01).

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| `App::images` with originals in R2 and in `assets/`: `src` and `srcset` with every declared width, in a page rendered on request, in a Server Island and in a page generated at build time | `src/images.rs`, `src/pages/` | `tests/local.mjs` | CI, manual and PR (`hermet dev`, at `/` and at `/blog`) |
| What is not answered: another width, a key outside `App::shared_r2`, another spelling of a key, a format the browser does not take | `src/images.rs` | `tests/local.mjs` | CI, manual and PR |
| What an image that cannot be made answers, with and without `.fallback_to_original()` | `src/images.rs` | `tests/local.mjs` (Cloudflare's errors are made up) | CI, manual and PR |

#### `examples/counter`: a Durable Object that counts

[examples/counter/README.md](examples/counter/README.md). Not deployed as a demo. Its deploy and its flow were run against Cloudflare by hand (2026-12-11); CI checks the deploy against a mock of the API, which answers as Cloudflare answered the same declarations that day.

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| The binding and the class with its storage | `cloudflare.rs` | `crates/hermet-build/tests/config_rs.rs` | CI, every push |
| The paths the class answers | `src/counter.rs` | `cargo test -p hermet-counter` (1 test) | CI, manual and PR |
| `Bindings::durable_object` from a form's handler: the form adds one and answers 303; 20 forms at once are all counted; a POST from another site (403) adds none | `src/counter.rs` | `tests/local.mjs` | CI, manual and PR (`hermet dev`, which runs the class in workerd) |
| `Bindings::durable_object` from a Server Island: the shared page's HTML holds no number, and the island reads it for each request | `src/pages/home.rs` | `tests/local.mjs` | CI, manual and PR (`hermet dev`) |
| The object's storage is kept between two runs of `hermet dev`, and `--fresh` empties it | `crates/hermet-cli/src/dev.rs` | `tests/kept.mjs` | CI, manual and PR |
| `hermet deploy` for this sample: the binding and the classes in the Worker upload; the lines for a class created, renamed and deleted, and for an entry that can be taken out, printed right after the upload (also when the next step, the cron triggers, fails); a class at Cloudflare that the file does not name stops the deploy with what to write; a declared class the built Worker does not export stops it before anything is sent | `crates/hermet-cli/src/deploy.rs` | `crates/hermet-cli/tests/deploy_mock.rs` | CI, manual and PR (a mock of the API) |

#### `examples/rooms`: rooms on a WebSocket route

[examples/rooms/README.md](examples/rooms/README.md). Not deployed as a demo. The rules are tested in more depth on the test site `examples/websocket-checks` (the table of Hermet's own checks below); this sample is the code to read.

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| The state of the routes (`WebSockets::Enabled`): Hermet's two classes and their bindings in the upload | `cloudflare.rs` | `crates/hermet-build/tests/config_rs.rs` | CI, every push |
| The room names the site allows, the messages as JSON, and the words a room keeps | `src/rooms.rs` | `cargo test -p hermet-rooms` (3 tests) | CI, manual and PR |
| The handshake: 101 from a page of the site, 403 from another site, the function's 404 for a name the site does not allow, 426 for a plain GET | `src/rooms.rs`, `src/manifest.rs` | `tests/local.mjs` | CI, manual and PR (`hermet dev`, which runs Hermet's two classes in workerd) |
| Separate per-IP limits on bell requests and WebSocket handshakes across rooms (429) | `cloudflare.rs`, `src/manifest.rs` | `tests/local.mjs` | CI, manual and PR (`hermet dev`) |
| The callbacks and the two sends: a word reaches the room, sender included, and no other room; a visitor who comes later is answered with what the room kept (the room's storage); the room is told who came and who left | `src/rooms.rs` | `tests/local.mjs` | CI, manual and PR (`hermet dev`) |
| A message that is not of the route's type closes the connection (1008) and reaches no callback | `src/rooms.rs` | `tests/local.mjs` | CI, manual and PR (`hermet dev`) |
| A form's handler sends to a room (`ctx.room(…).send(…)`): the bell reaches the room's connections and no other room; a POST from another site (403) rings none | `src/rooms.rs` | `tests/local.mjs` | CI, manual and PR (`hermet dev`) |
| The Client Island: it connects under the page's policy (`connect-src 'self'`); two windows on one room show each other's words and a window on another room shows none; the form sent by the Island does not load the page again, and a form that fails (503, or the site not reached) is shown on the page; a connection that ends is opened again | `src/components/room.html` | `tests/browser.mjs` | CI, manual and PR (Chromium, `hermet dev`) |

#### `examples/languages`: a site in two languages, with posts generated in the languages they were written in

[examples/languages/README.md](examples/languages/README.md). Not deployed.

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| The list of URLs to generate: each post in each language it was written in, made with `Lang::url` | `src/posts.rs` | `cargo test -p hermet-languages` (1 test) | CI, manual and PR |
| `.prerender()` and `.prerender_each(…)` on a site with languages: each URL written in its language, with its `lang`; a post's URL in a language it was not written in is a 404; `sitemap.xml` lists the URLs that were written | `src/manifest.rs`, `src/pages/home.rs`, `src/pages/post.rs` | `tests/local.mjs` | CI, manual and PR (`hermet build`, then `hermet dev`) |
| The `hreflang` links and `x-default` of a generated page and of a page of the Markdown folder: only the languages it was written in, none on a page in one language, each with the page's own canonical URL and each URL in `sitemap.xml` | `src/manifest.rs` | `tests/local.mjs` | CI, manual and PR (`hermet build`, then `hermet dev`) |
| A path without a language: redirected (302, private, no-store, `Vary: Accept-Language`) to the visitor's language among those the post was written in, or a 404 when it was written in none | `src/manifest.rs` | `tests/local.mjs` | CI, manual and PR (`hermet dev`) |
| The record of those languages as a module of the Worker: sent as a data module with the import in the main module; `hermet deploy --no-build` refuses it, or the module that reads it, changed since the build | `src/posts.rs` | `crates/hermet-cli/tests/deploy_mock.rs` | CI, manual and PR (a mock of the API) |
| A page rendered on request in each language, with a Server Island in the page's language; a page at its path only (`.unlocalized()`) | `src/pages/hello.rs`, `src/components/greeting.rs`, `src/pages/status.rs` | `tests/local.mjs` | CI, manual and PR (`hermet dev`) |
| An API, a webhook and a WebSocket route on a site with a prefix on every language: at their own paths, and at no language's path | `src/checks.rs` (mode local-checks) | `tests/local.mjs` | CI, manual and PR (`hermet dev`) |
| A folder of Markdown in both languages (`content/docs/en/`, `content/docs/ja/`), in the standard page: each page at the URL of its language, with its `lang`, its links and `{nav}` in that language; a page one language has not is a 404 in it, with a warning at build time; a path without a language is redirected to a language the folder has the page in, or is a 404; `sitemap.xml` lists the pages that were written | `src/manifest.rs`, `content/docs/` | `tests/local.mjs` | CI, manual and PR (`hermet build`, then `hermet dev`) |

#### `examples/login`: logging in with a code sent by email

[examples/login/README.md](examples/login/README.md). Not deployed as a demo: sending to any address needs Email Sending on the Workers Paid plan.

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| The email binding that may send to any address, from the site's sender only; the key of the codes is not in the configuration | `cloudflare.rs` | `crates/hermet-build/tests/config_rs.rs` | CI, every push |
| The email's text; the migrations make the tables Hermet needs (`LOGIN_TABLES_SQL`, `LIMITS_TABLE_SQL`) | `src/members.rs`, `db/migrations/DB/` | `HERMET_MODE=local cargo test -p hermet-login` (2 tests) | CI, manual and PR |
| `App::email_login`: an address gets a code by email and the request's cookie; the right code starts a session and the page for members opens; a member is made the first time | `src/manifest.rs`, `src/members.rs` | `tests/local.mjs` | CI, manual and PR (`hermet dev`, which keeps each email as a file) |
| A code is used once; without the request's cookie, with a wrong code or from another site nobody is logged in; `next` takes a same-site path only | `src/manifest.rs` | `tests/local.mjs` | CI, manual and PR |
| The counts: 5 answers to a request, 10 wrong codes an hour for a client, 5 codes an hour to an address, 30 attempts per client per hour for each form (then 429 with `Retry-After`) | `src/manifest.rs`, `db/migrations/DB/` | `tests/local.mjs` | CI, manual and PR |
| A member and a new address get the same answer from the first form; the local database holds no code | `src/manifest.rs` | `tests/local.mjs` | CI, manual and PR |
| The scheduled run removes the requests that expired, with their addresses, and keeps one that can still be answered | `src/lib.rs`, `cloudflare.rs` | `tests/local.mjs` (it runs `hermet dev cron`) | CI, manual and PR |

#### `examples/status`: a Hermet demo on Cloudflare's public status data

Not a status page: it is updated once a week; for Cloudflare's actual status see [cloudflarestatus.com](https://www.cloudflarestatus.com/). [examples/status/README.md](examples/status/README.md)

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| Pages rendered at build time (`/help/…`, `Page::prerender_each`) and on request (`/status` cached and purged, `/status/live` with `Cache::None`) in one site | `src/manifest.rs`, `src/pages/`, `src/bin/render.rs` | `hermet build`, `hermet-check-public` | CI, manual and PR; deploy workflow (`deploy-status.yml`) |
| Reading Cloudflare's status JSON | `src/source.rs` | `cargo test -p hermet-status` (on a saved copy in `tests/fixtures/`) | CI, manual and PR; deploy workflow |
| The weekly job (`App::cron`): 10 snapshots in the shared-data D1 (the eleventh overwrites the oldest), notices in the shared-data KV, purge of `/status` | `src/job.rs` | the job's SQL run 12 times in SQLite; the job on Cloudflare, every minute for a few minutes | Local; production, by hand (2026-11-27) |
| Its tables, created with `hermet d1 migrate` | `db/migrations/STATUS_DB/` | `crates/hermet-cli/tests/d1_migrate.rs` (a mock API); `--plan` before and after applying to the production D1 | CI, every push; production, by hand (2026-11-27) |

#### `examples/knowledge-base`: a knowledge base (articles, tag pages, search, your posts as CSV)

[examples/knowledge-base/README.md](examples/knowledge-base/README.md).

| Feature | Code | Checked by | Where it is checked |
|---|---|---|---|
| Builds; the search words and SQL, the CSV, the tag pages' rules (tags, query, links), the checks of a post, and the editor's label and name check as plain Rust | the whole site, `src/search.rs`, `src/csv.rs`, `src/tags.rs`, `src/post.rs`, `src/session.rs` | `cargo test -p hermet-knowledge-base` (24 tests), `hermet build`, `hermet-check-public` | CI, manual and PR; deploy workflow (`deploy-knowledge-base.yml`) |
| Published articles from the `articles` table of the site's one database, cached (a second request is a HIT) and tagged; 404 for an unknown article | `src/articles.rs`, `src/pages/home.rs`, `src/pages/article.rs`, `src/manifest.rs` | `tests/reading.mjs` | Production, by hand (2026-11-28) |
| Separate limits for login attempts per IP and searches per client | `src/lib.rs`, `src/manifest.rs`, `cloudflare.rs` | [`check-sample-limits.mjs`](scripts/check-sample-limits.mjs) | CI, manual and PR (`hermet dev`) |
| Keyword search: a GET API that receives `?q=` (`Api::get`), never cached, same origin only | `src/api/search.rs`, `src/search.rs` | `tests/reading.mjs` | Production, by hand (2026-11-28) |
| The search Island: results, `?q=` kept across a reload, typed markup as text, a failed search leaving no earlier results, hidden without JS | `src/components/search.html` | `tests/browser.mjs` (Chromium) | Production, by hand (2026-11-28; Firefox and Safari not checked) |
| Each user's posts as CSV (`Api::get(logged_in(…), …)`, `File::bytes(FileKind::Csv, …)`): 401 for a guest, only one's own rows, the formula guard, 403 from another site | `src/api/posts.rs`, `src/csv.rs` | `tests/reading.mjs`, `tests/browser.mjs` | Production, by hand (2026-11-28) |
| A tag's pages (`/tags/{tag}`): the default view cached by the Shared Renderer; a Server Island `with query("sort", "page")` renders other orders and pages; undeclared and broken query values change nothing | `src/pages/tag.rs`, `src/components/tag_listing.rs`, `src/tags.rs` | `tests/reading.mjs`, `tests/browser.mjs` (Chromium); `crates/hermet-cli/tests/check_rust.rs` for the macro and type errors | Production, by hand (2026-11-28); CI, every push (the framework's tests) |
| Demo login and the header Server Island (name, CSV link) | `src/api/auth.rs`, `src/components/header.rs` | `tests/reading.mjs`, `tests/browser.mjs` | Production, by hand (2026-11-28) |
| Posting, review and publishing: a posting limit per connecting IP, a writer's form that returns invalid input with reasons, paginated review of full submissions, rejection that frees space, approval that writes the article and purges cached pages, `only_for` on the pages and the forms | `src/api/posting.rs`, `src/api/review.rs`, `src/components/post_form.rs`, `src/components/review.rs`, `src/manifest.rs` | `tests/posting.mjs`, `tests/publishing.mjs`, `tests/posting-browser.mjs` (Chromium), through `tests/local.sh` | `hermet dev` with local storage and stand-ins for caching, purge and rate limiting, in CI (the first two) and locally. Cloudflare's own cache HIT and purge: a deployed Worker, by hand (2026-11-28) |
| A POST API at `logged_in(…)`, and a POST API and a GET API at `only_for(…)`: 401 for a guest, 403 for another member type, the handler not called, decided before the body and the query are looked at | `src/api/only_for_check.rs` (checks build only), `crates/hermet/src/runtime.rs` | `tests/only-for.mjs` (build `--mode local-checks`), through `tests/local.sh` | `hermet dev` with local storage: CI, local (2026-12-23) |
| A text and a file at `logged_in(…)` and `only_for(…)`: 401 for a guest, 403 for another member type, 200 for the right one, for a GET, a HEAD and a Range request; the handler not called for what is refused; never cached. `None`: 200 with `null` for JSON, 404 for a text and a file | the same | the same | `hermet dev` with local storage: CI, local (2026-12-23) |
| Its tables and sample data, with `hermet d1 migrate` | `db/migrations/DB/` | `--plan` before and after applying | Production, by hand (2026-11-28) |

#### Check-only sites

| Site | Feature | Code | Checked by | Where it is checked |
|---|---|---|---|---|
| `examples/prerender-worker` | `Page::prerender_each` and `Page::prerender` with the render program in the site's own package: one page with a Client Island (JS and CSP), one page at a path without a `{param}`, two pages in one layout (one generated, one rendered on request), two pages made of an HTML file alone (`hermet::html!`: one in the layout, one a whole document), one page whose `load` exists only at build time (`#[hermet::build_time]`, calling `hermet::built_html`), structured data in three of them (`Markup::json_ld`), and 404 for URLs that were not generated | `src/manifest.rs`, `src/pages/note.rs`, `src/pages/about.rs`, `src/pages/framed.rs`, `src/pages/on_request.rs`, `src/pages/built.rs`, `src/pages/plain.html`, `src/pages/terms.html`, `src/bin/render.rs`, `src/components/greet.html` | `tests/prerender.mjs` (`hermet build`, then `hermet dev`; also the `<lastmod>` of the one page that gives a date, `Page::prerender_each_dated`); `tests/json-ld.mjs` (the JSON-LD blocks, in Chromium); `crates/hermet-build/tests/generate.rs` (the generator called as a function) | CI, manual and PR; local |
| `examples/markdown` | Pages from folders of Markdown (`App::markdown`), three folders on one site. The standard page (`hermet::markdown::page`) for a folder of Markdown alone (`content/notes/`: the standard layout and CSS, `{nav}` that follows the subfolders, one of them without an `index.md`, `{pagination}`), and for a folder with a `layout.html` and a `style.css` (`content/blog/`; the layout has a `<style>` and a `<script>` of its own, and holds the element of a Client Island). A page function of the site's own for `content/docs/`, with a `style.css` too: five pages in one template, with a navigation from the folder's list and the pages before and after; the title and the description from the block at the top or the first heading; a table, a code block, footnotes, headings in Japanese and Devanagari, links between files with their headings; a draft that is not generated. The CSS and the policy of each page (a folder's pages have its CSS and its hash, the other pages do not); `css = "external"`; a folder of more than 100 pages; `sitemap.xml`; nothing of it in the Worker's Wasm; what stops the build, with the file and the line (a link to a heading no page has, HTML in a file, a key the block at the top does not have, a `<script>` of `layout.html` for an element of a Client Island of the site, an unknown value and a value after `</body>` in `layout.html`, the names of its `<style>` against the site's CSS, `url(…)` and `@import` in `style.css`). In Chromium: the layout's CSS, its Client Island's button, and the JS of its `<script>`, which the policy of the other pages stops | `src/manifest.rs`, `content/notes/`, `content/blog/` (`layout.html`, `style.css`), `content/docs/`, `src/pages/doc.rs`, `src/pages/doc.html`, `src/pages/home.html`, `src/components/menu.html` | `tests/markdown.mjs` (`hermet build`); `tests/browser.mjs` (Chromium, on `hermet dev`); the unit tests of `crates/hermet/src/markdown.rs`, and of `markdown_layout.rs` and `css.rs` in `crates/hermet-syntax` | CI, manual and PR; local |
| `examples/prerender-refusals` | Pages the manifest refuses stop the Worker at startup: pages that cannot be prerendered (a Server Island, `only_for`), and a page rendered on request whose `load` is marked `#[hermet::build_time]` | `src/lib.rs`, `src/pages/note.rs` | `tests/prerender.mjs` of `examples/prerender-worker` | CI, manual and PR; local |
| `examples/client-loading` | A library in `src/modules/` (uPlot) loaded by a Client Island with `import()`; JS loaded on the first hover, keyboard focus or touch (`load="hover"`), when its element comes on screen (`load="visible"`), and when a media query matches (`load="media …"`); JS only on the pages that have its element (`for`: rendered on request, generated at build time, and from a Server Island), under the policy every site has | `src/components/chart.html`, `src/modules/uplot.js`, `src/components/reveal.html`, `src/components/seen.html`, `src/components/narrow.html`, `src/pages/late.rs`, `src/pages/generated.rs` | `tests/loading.mjs` (Chromium, on `hermet dev`) | CI, manual and PR; local |
| `examples/search` | A render package of its own with JavaScript: a search box that is a Client Island of the render package, and the search index, a module the render program makes from the pages (`hermet::built_modules`); the site declares a Service Worker, so the search works offline | `render/src/components/search.html`, `render/src/main.rs`, `content/` | `tests/search.mjs` (Chromium, on `hermet dev`) | CI, manual and PR; local |
| `examples/offline` | The site's Service Worker (`Config::service_worker`): generated pages open offline with an external font, images and a Client Island loaded later; a failed installation keeps the version before; a new version waits for open tabs; the pages of two folders of Markdown keep each folder's CSS offline, across a deploy that changes one folder's `style.css` and one that removes it; the pages of two more folders run the JS of their `layout.html` offline (loaded with the page; loaded later with a module of the site, beside the site's own loader), across a deploy that changes one folder's `<script>` and one that removes it; another scope and `ServiceWorker::removed()` remove the earlier registration | `cloudflare.rs`, `src/pages/doc.rs`, `src/components/note.html`, `src/modules/words.js`, `content/` | `tests/offline.mjs` (Chromium, on `hermet dev`; twelve deploys) | CI, manual and PR; local |
| `examples/shared-kv-checks` | A KV the Shared Renderer reads (`App::shared_kv`): read-only through `Shared`, an ordinary KV through `Bindings` in the Gate and the scheduled job; declaring the session KV as shared data stops the Worker at startup | `src/lib.rs`, `src/gate.rs`, `src/pages/kv.rs` | `tests/shared-kv.mjs` (starts `hermet dev` three times, seeds local KV with `hermet dev kv`, runs the job with `hermet dev cron`) | CI, manual and PR; local |
| `examples/keep-checks` | Pages kept across deploys (`Page::keep_across_deploys`), without and with Server Islands: which cached responses a deploy ends and which it keeps, and `Purge::Page` on a kept page | `src/lib.rs` | `tests/local.mjs` (on `hermet dev`: every cached response under the key the Gate names, the placeholders of the kept page with Server Islands and their fragments, the purge); `tests/versions.mjs` (the Gate of one version reaching the Shared Renderer of another, and the site's own 404 and 500 kept as they are, on `workerd`); `tests/deploys.mjs` (deploys the site seven times to Cloudflare, each deploy changing one thing: Rust alone, the page's version, its seconds, a template, the layout of the page with Server Islands) | CI, manual and PR (`local.mjs`, `versions.mjs`); on Cloudflare by hand (`deploys.mjs`) |
| `examples/languages-checks` | The cache and the purges of a page in languages: one entry per language, `Purge::Page` of one language's URL and `Lang::purges` for every language, a cached 404 before a translation, the `hreflang` links of a page rendered on request before and after a translation is added and removed (`ctx.set_available_languages`), a page kept across deploys, a page at its path only (`.unlocalized()`), from a form and from a queue's consumer. A form in the language of its page (`context::Form<Lang>`, `{hermet:lang-field}`): the field in the form, in a part of the `load` and in a Server Island, the redirect and the page shown again (422) in the form's language with the reasons in it (`FormState::worded` with `ctx.locale()`), the 400s of the field, an Island of another language type on the page shown again (500, no Island run), and the field where no language is known. Logging in by email in the visitor's language (`EmailLogin::with_locale`): the guest redirect per language, the pages shown again, the email and the code page in the form's language, `next` kept as it was sent, the 400s of the field before an email or a count, and a flow without `with_locale` | `src/lib.rs` | `tests/local.mjs` (on `hermet dev`: what the Shared Renderer's cache answers, MISS or HIT, and the text each copy was rendered with; `hermet dev queue`; the emails `hermet dev` keeps as files) | CI, manual and PR |
| `examples/access-checks` | Pages, forms and APIs for the people of an Access application (`cloudflare_access`): which tokens are let in, what happens when the team's keys change or cannot be read, what each route answers, that people who share a cached page each see themselves alone in its Server Islands, and the stand-in of `hermet dev --access-email`: off until a person is named, and not in the build | `src/lib.rs` | `tests/verify.mjs`, `tests/dev.mjs` | CI, manual and PR; local (workerd alone, with a stand-in for the team's keys) |
| `examples/websocket-checks` | The WebSocket routes, with two routes and their rooms: which handshakes the Gate lets through (an `Origin` that is the site's) and what the others are answered, and that the Gate tells the room of a connection in a header of its own (one the browser sends is not used); who in a room receives what, what a callback reads, the room's storage; the messages that do not fit (size, binary, not JSON, not the route's type) and the Close code of each; a handler's send to a room and what it is refused for; a mode whose routes are stopped. Members on a route: who a route with `only_for` lets in and what the others are answered (401 for a guest, 403 for another member type), a limit on handshakes (429), which a route with a room's name in its path counts for all its rooms together, with `Limit::brake` and with `Limit::exact`; what a callback reads of the member; the same limit on a GET API, for a member type (`only_for(…)`) and for whoever asks (a path alone): it is applied after who may ask and after the query, before the handler, and at a route with a `{name}` in its path the values share one count; the calls that end a session (a logout, a login that ends the earlier session, `revoke_user`) and `disconnect_member`, each closing the connections it covers and no others, with the Close code (4401 for a session that ended or expired, 4403 for a member taken out of a room); a session's expiry, at which the room's alarm closes the connection and after which nothing is sent to it; the end of a session that falls between the Gate's registration and the room accepting the connection; an expiry that comes while the next connection is being accepted, which leaves that connection its own; a login that fails (values that are refused, an earlier session that cannot be ended), which leaves the earlier session and its connection as they were and stores no new session, and the state of the closing a login answers (`start_with_disconnect`); a logout sent with another user's tag in the cookie, which closes the connections of the session's owner and no one else's; a connection the room has closed and whose browser has not answered yet, from which no message is passed on; a connection that ends with an error and then closes, whose departure `closed` reports once; a room of before the header (pre-release `main`), whose refusal the Gate answers 503 with nothing put into the URL; the answers `Complete`, `Pending` and `ExpiredUnconfirmed` of `end_with_disconnect`, `revoke_user_with_disconnect` and `disconnect_member`, and their retries, against a room that is made to lose its notices, with the times at which the record's alarm tells the room again; a record that does not answer: the three tries within a call, `Unrecorded` and the errors, and an answer that is lost after the record saved; the room's own check of the session store: a session whose end never reached the record is closed at the next send a minute after it was last confirmed (and its message reaches no callback), a marker that cannot be read holds back the one connection and closes none, how many keys a check reads (also more than the 100 of one operation), who is held back in the 10 seconds a room waits after a failed read (at the real interval), and what waits for a room while a read does not answer; a logout whose markers cannot all be written: when it fails, what stays as it was, and what the logout sent again does; a logout with an ID the session KV does not show: a handshake of that session after it, or overlapping it, opens no connection, a session made by logging in again connects, and the 64 such ends a user's record keeps; a logout form that sends the visitor to a page of the site when the logout could not be confirmed, with no cookie deleted, and in Chromium (`tests/logout.mjs`) that page as the visitor sees it and the logout sent again from it (the site turns on `hermet`'s `test-faults` feature, which is for Hermet's own tests). A mode whose routes are stopped, started on the storage the mode with the routes left, and a build whose manifest registers no route any more: the end of a session still reaches the record and the rooms. And the state a mode writes for the routes (`Worker::websockets`), one mode per state on one code: with the routes on or stopped the Worker exports Hermet's two Durable Object classes, and the build names the routes that are stopped; with their data deleted, or nothing said, the build stops while the code registers a route (it reads the routes from the built Worker, without running it), and without the routes the Worker exports neither class and carries none of their code. A route's ID registered at two places stops the build as well; a route's constant that nothing registers is no route | `cloudflare.rs`, `src/lib.rs` | `tests/rooms.mjs` and `tests/members.mjs` (a WebSocket client on a plain socket, against `hermet dev`; `tests/ws.mjs` is what the two share); `tests/logout.mjs` (Chromium, against `hermet dev`); `tests/modes.mjs` (builds each mode, with the routes and without, and starts `hermet dev` on the builds); `tests/record.mjs` and `tests/cost.mjs` (a user's revocation record: what it does, and what it reads and writes); `websocket_classes_against_a_mock_api` in `crates/hermet-cli/tests/deploy_mock.rs` (the classes created, kept, refused when left out, deleted) | CI, manual and PR; local |

### Local vs. production

`hermet dev` and `wrangler dev` behave differently from production in the following ways. Verify Cloudflare's own caching and purge, streaming, and overlapping `_headers` rules after deploying.

| | `hermet dev` | `wrangler dev` | Production |
|---|---|---|---|
| Workers Cache | A stand-in in memory (MISS, then HIT; no eviction, one place) | Not active (the Shared Renderer entrypoint runs every time) | Active |
| purge | Removes what it names from the stand-in at once; no rate limit | Does nothing | Works (rate limited; takes seconds to reach every data center) |
| Rate Limiting | A stand-in that counts exactly, in memory | Miniflare's simulator (counts exactly) | Approximate, per location: more calls than the limit can pass |
| Cloudflare Access | No one is let in; `--access-email` names a person, whose token is signed locally (no policy, no login) | Not there: `cloudflare_access` answers 403 | The team's applications and policies |
| D1, KV, R2 | Stand-ins on workerd's SQLite; limits and replication are not there, and R2 has no multipart uploads | Miniflare's simulators | The services |
| Cron triggers | Not fired on their schedule; `hermet dev cron` runs the scheduled job once | Not fired on their schedule; a local URL runs the job once | Fired on their schedule |
| Incoming email | None arrives; `hermet dev email` hands one message over, and nothing it forwards or replies is sent | Its own way (not run with a Hermet site) | Email Routing, by the domain's routing rules |
| Queues | A stand-in in memory: a batch starts at once, a retry is delivered again at once (`retry_delay` is not waited for), a delay is not waited for, one batch at a time; `hermet dev queue` puts a message in | Miniflare's simulator (not run with a Hermet site) | The service: a batch waits up to `max_batch_timeout`, a retry waits `retry_delay`, batches run at once up to `max_concurrency`, and a message can be delivered again after it was finished |
| Workers AI | Answers from the site's `dev/ai.json`; no model is called | The real models: calls reach Cloudflare and are billed | The real models, billed |
| Cloudflare Images | Not resized: every width is the original | Not run with a Hermet site | The service: the declared widths, in AVIF, WebP, JPEG or PNG |
| Durable Objects | The site's classes, run by workerd in the local Worker; storage on the disk, kept until `--fresh`. A rename or a deletion is not carried out | The site's classes, run by Miniflare (the counter sample was run with Wrangler 4.172.1) | The service: a deploy creates, renames and deletes the classes |
| Compression (gzip, br) | Not compressed | Streamed with gzip and br too (tested with Wrangler 4.177.0) | Streamed chunk by chunk |
| Several `_headers` rules matching the same URL | Applied in the order written | Applied in the order written | Not necessarily in the order written (with `/x/a/` and `/x/*`, the wildcard's value came first). Do not write rules that depend on order |
| A `_redirects` source containing `..` (`/g/x/../old/`) | Collapsed (to `/g/old/`) and redirected, as in `wrangler dev` | Collapsed (to `/g/old/`) and redirected | Not redirected |

### CLI (`hermet new`, `hermet check`, `hermet build`, `hermet dev`, `hermet deploy`)

```sh
# hermet is installed as in "Prerequisites" above
hermet new my-site                          # creates the smallest site that runs (see "Create a minimal site" above)
hermet new .                                # the same site in the current folder, named after it; no file is written over
hermet new my-docs --template docs          # starts from a template instead: docs is a site of Markdown pages (content/*.md)
hermet new my-blog --template blog          # blog is an HTML home page and a blog of Markdown posts (content/blog/*.md)
hermet new my-guide --template i18n         # i18n is a site in English and Japanese (content/en/*.md, content/ja/*.md)
hermet new my-list --template todo          # todo is one page with a list of tasks, a Client Island
hermet new --help                           # lists the templates
hermet --help                               # lists the commands (hermet <command> --help: the options of one)
cd my-site
hermet check                                # checks cloudflare.rs (every mode), templates, CSS, and Client Island JS (the site's own code is not compiled)
hermet check --deploy                       # also checks that hermet deploy can deploy mode default (--mode <name> for that mode)
hermet check --format json                  # for each problem: a stable error code, the file, the config key, and how to fix it
hermet check --full                         # then builds the site's code as well (cargo build: also catches what the macros and code generation reject)
hermet --version                            # which hermet this is (also -V)
hermet update                               # moves the site to the version of this hermet (see "Moving a site to a newer version" below)
hermet agents                               # prints the notes for AI coding agents (see "Notes for AI coding agents" below)
```

- `hermet --version` prints three lines and exits 0. The first, `hermet <version>`, is the one for scripts and reports; a site made by `hermet new` without `--hermet-path` depends on Hermet at the tag `v<version>`. The other two are the pins compiled into this `hermet`, the versions it is tested with: the workerd that `hermet dev` downloads, and the commit of workers-rs whose worker-build `hermet` installs for itself. They are not read from what runs. With `HERMET_WORKERD_BIN` set, `hermet dev` runs that executable whatever its version, and a build uses a worker-build found on `PATH` when it has the expected version number, also one whose origin cannot be verified (with the warning `tool.worker_build_unverified`), so a report from such a machine should name those as well.
  ```
  hermet <version>
  workerd <version>
  worker-build <first 7 characters of the commit> (workers-rs)
  ```

- In text diagnostics, `hermet update` and `hermet d1 migrate`, control characters in file names and values appear as escapes such as `\n` and `\u009b`. The same applies to Unicode line and paragraph separators and text direction controls. This changes only the display. `hermet check --format json` keeps the original field values, and D1 compares and runs the original SQL.
- `check` calls the same diagnostics (`hermet-build`) as the build (`build.rs`). Everything under [Mistakes the build catches](#mistakes-the-build-catches) is found without compiling, except what the macros reject (misspelled template fields, Load arguments, and so on). It reports all problems rather than stopping at the first.
- `check --full` runs both steps in one run: the checks above, then `cargo build --target wasm32-unknown-unknown` (a debug build), which compiles the site's code and finds what only the compiler finds (a field a template's type does not have, a mistake in `islands { … }`) and what is found only when code is generated (a page and its layout with a Server Island placeholder of the same name: `cargo check` does not generate code, and passes it). The second step runs also when the first found problems, so both lists come together: the problems of the checks are printed first, then the compiler's output, then one line that counts them. When the Rust that builds the site does not have the `wasm32-unknown-unknown` target, the second step is not started: the problem is `tool.wasm_target_missing`, with the command that adds the target. `hermet build`, `hermet dev` and `hermet deploy` report it only when Rust was not installed with rustup, because worker-build adds the target itself otherwise.

  | Command | What it is for |
  |---|---|
  | `hermet check` | the fast check of every day; the site's code is not compiled |
  | `hermet check --full` | the same, and the site's Rust code built through code generation (a debug build) |
  | `hermet build` | the files that are published (a release build), and the built Worker started once to check its manifest |

  - Every site is built the same way, and the build covers what `cargo check` would: the library and the site's programs (the render program of static generation among them). The debug build is kept in the site's `target` folder beside the release build of `hermet build` (a few hundred megabytes on a small site), and a run after an edit compiles only what changed.
  - When the configuration could not be read (`cloudflare.rs` does not compile, the mode is not registered), `cargo build` is not run and the last line says so: the site's build script would stop for the same reason.
  - A mistake inside a template's HTML or `<style>` can be named twice, by the checks and by `hermet::template!` when the code is compiled, with the same file and line. A type whose template was refused can bring one more compiler error where it is used.
  - With `--format json`, `cargo_check` is `true` or `false` when the step ran and `null` when it did not (the name is kept from when the step was `cargo check`); the compiler's own output goes to standard error.
  - For the second step after problems, the site's build script is told (`HERMET_CHECK_ONLY=1`, set by this command on its `cargo build` only) to stop for none of the problems already listed and to write no build: the pages and files of the last build (`.hermet/public`) stay as they are, also when the problem is in another mode and the mode being compiled has none. `hermet` does not hand the variable on from the environment it was started in, and Cargo runs the build script again for the next build.
- **The Worker and its public files are of one build.** `.hermet/public` is one folder for every kind of build, and a build with other features, another mode or another `HERMET_FONT_CSS` can write other files there (`hermet check --full` is one: it builds without the features named in `cloudflare.rs`). `hermet build` then writes its own files again, and compiles the site's crate again for it. When the last build of any kind wrote the same files, nothing is compiled again.
  - After each build, `hermet build`, `hermet dev` and `hermet deploy` look in `.hermet/public` for every JavaScript and CSS file the built Worker names. When one is not there, they stop with `build.public_file` and the name of the file, before the build record is written and before anything is uploaded. The next build writes the public files again. With `--no-build`, `hermet dev` and `hermet deploy` make the same check and stop.
- **`hermet build` starts the Worker it has built once, to check its manifest.** The manifest (`App::new()…`) is built when the Worker starts, and the mistakes it stops on (a route declared twice, and the others under [Mistakes the build catches](#mistakes-the-build-catches)) are found only then: compiling the code does not run it. So after the build and the checks of its output, and before the build record is written, `hermet build` starts the built Worker in workerd (the pinned one that `hermet dev` uses: downloaded once to the cache folder and checked by SHA-256, or the executable `HERMET_WORKERD_BIN` names) and asks its Shared Renderer one internal path. The Shared Renderer answers after it has built the manifest. A manifest that stops stops the build: `error [build.manifest]` with the manifest's own message, and no build record.
  - Every build that writes a record runs it: `hermet build`, the build inside `hermet deploy`, and the build of `hermet dev` (at its start and at each rebuild). `hermet deploy --no-build` and `hermet dev --no-build` take only the record of a build that passed it. There is no option to leave it out.
  - Only the Shared Renderer runs, through its named entrypoint, with one binding (the value below) and nothing else: no storage, no secrets, no queues, and no network (its outbound requests go to a network that allows nothing). The Gate and its middleware, Loads, forms and APIs are not called. It runs the release build's files as they are, with the mode's compatibility date and flags, and the build record describes those same files.
  - The answer counts only when it is a random value made for this check and given to this workerd in its configuration, never in the request. The socket is opened by `hermet` and handed to workerd, so a server left running from another run cannot answer in its place. The first response is the answer: a redirect is not followed. Each check writes workerd's files to its own new folder under `.hermet/manifest-check`, so checks of the same site at the same time do not share files; workerd is stopped and that folder removed whatever the outcome.
  - The path is reached only through the Shared Renderer's named entrypoint, which nothing outside the Worker can call. Through the Gate it is a 404 like any path without a route (no route may start with `/__hermet/`), and a Worker that is not started for the check does not answer it.
  - It asks the Shared Renderer. The Gate builds its own manifest from the function it is given; when both entrypoints are given the same one (`hermet::cached_app!(manifest::app)` in both, as `hermet new` writes them), the check covers the Gate's too. A site that gives the Gate another function is checked for the Shared Renderer's only.
  - It adds about 50 milliseconds to a build (measured on `examples/min-form`, `examples/counter` and `examples/shop`), and about 370 bytes to the Worker's Wasm.
  - A Worker built with a Hermet older than the check, or with an earlier version of it (as in 0.13.0), cannot answer it. That is read from the built Wasm before anything is started, and the build stops saying so: build the site with the `hermet` crate of the command's version (`hermet update` for a site that names a tag; a path, a branch or a commit is changed in `Cargo.toml` by hand). A Worker of another Hermet version with the same version of the check is checked as any other. A Worker that can answer and does not (no answer in time, another answer, workerd ended) is a failure of the check, shown with what workerd printed, and is not taken for an older version.
  - The build record says the build was checked (its format is version 2, and version 3 for a development build of `hermet dev`, which `hermet deploy --no-build` does not take). A record written by an earlier `hermet`, whose build did not check the manifest, is not taken by `--no-build`: build again.
- Exit codes: 0 for no problems, 1 for problems found, 2 for invalid arguments and the like.
- The site and the `hermet` command are two installs of Hermet: the site's `build.rs` runs the `hermet-build` its `Cargo.toml` names, and the command runs its own. "The same diagnostics" holds while they are the same version. `check`, `build`, `dev` and `deploy` warn when the `hermet-build` the site's build script is built with is another version than the command (`site.hermet_version`, with both versions and what to do: `hermet update` to move the site to the command's version, or the install line of the site's version; `dev` says it once, not at each rebuild). Which one that is comes from Cargo (`cargo metadata` in the site folder, after it has brought `Cargo.lock` in step with the manifests), so in a workspace each site is compared with its own copy. It is a warning: trying a newer `hermet` on an older site stays possible, except where a check stops the older code, as the old name of the Shared Renderer does in 0.14.0. Path dependencies (`hermet new --hermet-path`, the samples here) are not compared. Only the version numbers are compared, not a branch or a commit against the tag. `secret put` and `d1 migrate` do not give the warning.
- `hermet dev [--mode <name>] [--port <n>] [--fresh] [--no-build] [--no-watch] [--watch <path>] [--allow-host <name>] [--access-email <address>]` serves a mode's build on this machine with workerd alone: see workflow B under [Development workflow](#development-workflow-with-or-without-wrangler).
- `hermet dev exec [options] -- <command>` starts the site the same way, runs the command against it, stops the site, and ends with the command's exit status: see the same workflow.
- With `--deploy` (or `--mode <name>`), it also checks that `hermet deploy` can create a Worker that matches the configuration of that mode (`default` without `--mode`). It stops on any of: an unusable Worker name; a placeholder value left as is (`<…>`); an unsupported setting. The `worker-build` version (0.9.0) and where it was installed from are checked in this mode, and by `hermet build` and `hermet deploy` (when it builds); plain `hermet check` does not need `worker-build`.
- Before anything else, `check` (and `build`, `deploy`, `secret put`, `session-key`) stops when the site has no `cloudflare.rs` (`config.missing`) or has `wrangler.toml`, `wrangler.json` or `wrangler.jsonc` next to it (`config.wrangler_file`, with that file's name). `.hermet/wrangler/<mode>.json`, which the build writes for `wrangler dev`, is not at the site root and is fine.
- Hermet's runtime is not released on crates.io (the crates named `hermet` and `hermet-macros` there are placeholders without code; only the `hermet` command and the three crates it is made of are released there). `hermet new` writes dependencies on this repository's git URL at the tag of the `hermet` that ran (`v<version>`). With `--hermet-path <checkout>`, it writes paths into that checkout instead, for working on Hermet itself, where the tag of the checkout's version may not exist yet.

### Moving a site to a newer version (`hermet update`)

**Upgrading from 0.15.1.** You can now serve a whole site under a path on an existing host with [`Config::base_path`](#a-whole-site-under-a-path-base_path). If you leave it unset, Hermet builds and serves the site as before.

The images and fonts of a site now go in `assets/`, and `hermet::asset_url!` gives their URLs. `static/` and `hermet::static_url!` are deprecated: they work as before in every 0.x version, and are removed in 1.0.0. Nothing has to change now. To move a site, see [`static/`, the older directory](#static-the-older-directory): it is a rename, and one difference to know before it. Only the files of `assets/` that the site names are published, where every file of `static/` was.

The first `hermet dev` after the upgrade recompiles dependencies without debug information. The render program now has its own build directory and [two optimized libraries](#development-workflow-with-or-without-wrangler). When we upgraded hermet.build from 0.15.0 on Linux with 4 cores, the first start took about a minute, including 4 to 7 seconds for that optimization. The next start took about 3 seconds. Files from the previous build remain in `target/` (about 2 GB in this test). `cargo clean` removes them and the next build compiles everything again.

`hermet build` and `hermet deploy` now compile the Worker and the render program of a site with static generation [at the same time](#rendering-and-serving-html), which needs more memory than before. With less than 2 GB available they compile one after the other, as before.

With `Worker::domains`, `hermet deploy` used to remove a domain that serves Cloudflare's Worker Previews alone, and to stop at a listed domain that serves Previews too. Both now stay as they are. A domain that serves production and Previews and is not in the list stops the deploy, where it was removed before: name it in the list, or change it in the Cloudflare dashboard.

`hermet deploy` now [keeps five kinds of settings](#settings-that-a-deploy-keeps) of a Worker that exists when `cloudflare.rs` does not set them: limits, Observability, Logpush, Placement and Tail Workers. Earlier versions removed them without saying so. The [CPU limit](#the-cpu-limit) can now be written in `cloudflare.rs` too, with `.cpu_ms(…)`.

- **Check these settings in the Cloudflare dashboard if you ever set them there.** An earlier deploy may have removed them. Upgrading does not bring them back, so set them again once.
- Taking `.observability(…)` out of `cloudflare.rs` no longer turns Observability off. Write `.observability(Json::obj([("enabled", false.into())]))` to turn it off.

**Upgrading from 0.15.0.** Check each deployed Worker in the Cloudflare dashboard, even if you skip 0.15.1. Earlier versions may have turned an address back on after you disabled it. **Updating the CLI does not close addresses that are already enabled.** If your site should answer only on its own domain, set `.workers_dev(false).preview_urls(false)` on the Worker in each mode of `cloudflare.rs`, deploy each mode and check that the result says `disabled` for both settings. See [GHSA-4x7q-9g56-p89q](https://github.com/toshi-kuji/hermet/security/advisories/GHSA-4x7q-9g56-p89q) for affected versions and configurations.

Starting with 0.15.1, `hermet deploy` keeps disabled addresses off on existing Workers unless `cloudflare.rs` explicitly enables them.

- To enable an address you turned off in the dashboard, use `.workers_dev(true)` for `workers.dev` or `.preview_urls(true)` for preview URLs.
- With a domain or route, `.workers_dev(true)` alone preserves the preview setting on an existing Worker and leaves previews off on a new Worker. Add `.preview_urls(true)` if you want them enabled.
- If you remove the last route with `triggers::fetch_detached` and want to use `workers.dev`, add `.workers_dev(true)`.

As before, `.workers_dev(false)` alone turns both off.

**Upgrading from 0.14.4.** A site with [queues](#queues-background-jobs-and-retries) says once which type each queue carries, and the compiler checks what is sent and what the consumer reads against it. `hermet update` does not make this edit; until it is made, `hermet check --full` and `hermet build` stop and show the line to add for each queue. In `src/lib.rs`:

| Before | Now |
|---|---|
| `hermet::bindings!();` | `hermet::bindings! { JOBS: Queue<crate::jobs::Notify> }`, with one entry per queue: the binding that sends to it, or its consumer (`GIVEN_UP: Consumer<crate::jobs::Notify>`) where the site only receives from it, as from a dead letter queue |

- `ctx.queue(…)` takes the constant only. For a plain name, `ctx.queue("JOBS")`, write `ctx.queue(bindings::JOBS)`.
- `ctx.queue(…)?` is a `hermet::QueueSender<Notify>` in place of the `worker::Queue`. `send` and `send_batch` take what they took, when it is of the queue's type. A value of another type with the same JSON (a struct that borrows, or `serde_json::json!`) has to become the queue's type. For `send_raw`, `send_raw_batch`, `metrics`, or a function of your own that takes `&worker::Queue`, add `.untyped()`.
- `hermet::Queue` and `hermet::Consumer` have the message type as a parameter, where a function of your own names them: `hermet::Queue<Notify>`.
- A closure given to `App::consumer` no longer needs the type of its message: `|ctx, job| async move { … }`.
- What is in a queue does not change: the messages are the same JSON.

**Upgrading from 0.13.0.** The Renderer is now named the Shared Renderer, in the documentation and in the code. A site's `src/lib.rs` names it in three places:

```rust
#[event(fetch, entrypoint = "SharedRenderer")]                                                     // was "Renderer"
async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {               // was renderer
    hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await               // was hermet::renderer
}
```

`hermet update` makes these edits when the file is as `hermet new` wrote it. A file you have changed is kept as it is, and the command prints the lines to change. The old names are not accepted beside the new ones: until they are changed, `hermet check` and `hermet build` stop with the file and the lines. The response headers that begin with `x-hermet-renderer-` now begin with `x-hermet-shared-renderer-`, and `hermet-renderer` in `Server-Timing` is `hermet-shared-renderer`: change them in tests or monitoring that read them.

Cloudflare keeps a separate cache for each entry point, so the rename also starts a new cache:

- The first deploy with the new name starts with an empty Shared Renderer cache, also for pages with `keep_across_deploys()`.
- What was cached under `Renderer` cannot be purged from `SharedRenderer`. The new version never serves it, so there is normally nothing to do: it expires.
- To remove it all the same, run `Purge::Everything` in the older version before you upgrade. A page that is requested between the purge and the switch to the new version is cached under the old name again, so mind the traffic at that moment.
- If you roll back to the older version, it can serve an entry from before the upgrade that has not expired. If that matters, purge again in the older version.

The `load` of a page, a Server Island, the handlers of forms, APIs, webhooks, queues and the scheduled job, and the functions of a WebSocket route take one context in place of the arguments of before. `hermet update` does not make this edit, and `hermet check --full` names each function that still has the old arguments:

| Registered with | Before | Now |
|---|---|---|
| `Page::at`, `PageBody::new` | `(shared: Shared)`, `(shared: Shared, params: RouteParams)` | `(ctx: context::Page)` |
| `Page::at`, `PageBody::bundled` | `(params: RouteParams)` | `(ctx: context::BundledPage)` |
| `Page::at`, `PageBody::per_member` | `(shared: Shared, member: Member)`, `(shared: Shared, params: RouteParams, member: Member)` | `(ctx: context::MemberPage)` |
| `Page::at`, `PageBody::per_member_bundled` | `(member: Member)`, `(params: RouteParams, member: Member)` | `(ctx: context::BundledMemberPage)` |
| A template's `islands { … }` | `(deps: GetDeps, session: Option<Session>, params: RouteParams)` | `(ctx: context::ServerIsland)` |
| The same, `with query(…)` | `(deps: GetDeps, session: Option<Session>, params: RouteParams, query: Query)` | `(ctx: context::ServerIslandWithQuery)` |
| `Api::get` | `(deps: GetDeps, session: Option<Session>, query: Query)` | `(ctx: context::ApiGet)`, and `(ctx: context::LoggedInApiGet)` at `only_for(…)` |
| `Api::post` | `(deps: Deps, session: Option<Session>, body: ApiBody)` | `(ctx: context::ApiPost, body: ApiBody)`, and `(ctx: context::LoggedInApiPost, body: ApiBody)` at `only_for(…)` |
| `Form::at` | `(deps: Deps, session: Option<Session>, form: FormData)` | `(ctx: context::Form, form: FormData)` |
| `Download::private`, now `Api::get(logged_in(…), …)` or `Api::get(only_for(…), …)` | `(deps: GetDeps, session: Session, params: RouteParams)` | `(ctx: context::LoggedInApiGet)` |
| `Download::public`, `Download::public_file`, now `Api::get(shared(…), …)` | `(shared: Shared, params: RouteParams)` | `(ctx: context::SharedApiGet)` |
| `Download::bundled`, now `Api::get(bundled(…), …)` | `(params: RouteParams)` | `(ctx: context::BundledApiGet)` |
| `hermet::websocket_route!` | `(deps: GetDeps, session: Option<Session>, params: RouteParams)` | `(ctx: context::WebSocket)` |
| `Webhook::at` | `(deps: WebhookDeps, body: WebhookBody)` | `(ctx: context::Webhook, body: WebhookBody)` |
| `App::consumer`, `App::consumer_concurrent` | `(job: Notify, deps: QueueDeps)` | `(ctx: context::Queue, job: Notify)`: the context is first |
| `App::cron` | `(deps: CronDeps)` | `(ctx: context::Cron)` |
| `.opened(…)`, `.closed(…)` of a WebSocket route | `(room: RoomDeps<Line>, connection: …)` | `(ctx: context::Room<Line>, connection: …)` |
| `.message(…)` | `(room: RoomDeps<Line>, connection: Connection<Line>, post: Post)` | `(ctx: context::Room<Line>, connection: Connection<Line>, post: Post)` |
| `.from_handler(…)` | `(room: RoomDeps<Line>, notice: Notice)` | `(ctx: context::Room<Line>, notice: Notice)` |

In the function, with `use hermet::context;`:

- A page's `load()` without arguments does not change when it goes to `Page::at`. One given to a `PageBody` takes its context, as it took the arguments of before.
- The row of a page is the one that has what its `load` took. A `load` that took `Shared` and did not use it can take `context::BundledPage`, or nothing: the page can then also choose `.until_deploy()` and `.prerender()`.
- `shared` is `ctx.shared()`, a `&Shared`, `params` is `ctx.params()`, a `&RouteParams`, and `member` is `ctx.member()`, a `Member` as before. Where the code had `&shared`, write `ctx.shared()`.
- A Server Island's `session` was an `Option<Session>` and `ctx.session()` is an `Option<&Session>`: to keep a part of it, clone that part (`s.user.id.clone()`).
- `deps.` is `ctx.`, `query.get(…)` is `ctx.query().get(…)`, and `params.require(…)` is `ctx.params().require(…)`.
- `session` is `ctx.session()`, an `Option<&Session>`: `ctx.session().ok_or(Reject::Login)?` for a user who must be logged in. In a handler at `logged_in(…)` or `only_for(…)` it is a `&Session`, as Hermet answers a guest before the handler.
- `deps.shared()` is `ctx.shared()`, a `&Shared`: write `ctx.shared()` where `&deps.shared()` was, and `ctx.shared().clone()` where the code needs a `Shared` of its own.
- A function of your own that takes `&Deps` accepts `&ctx` in a form and an `Api::post`. `GetDeps` is no longer part of the public API: a function of your own that takes `&GetDeps` takes the part it uses in place of it, such as `&Bindings` (`ctx.bindings()`) or `&Shared` (`ctx.shared()`).
- `WebhookDeps`, `QueueDeps`, `CronDeps` and `RoomDeps` are gone, and `context::Webhook`, `context::Queue`, `context::Cron` and `context::Room` have the same methods, with one renamed: `room.room()`, the room's name, is `ctx.room_name()`. A webhook and a consumer purge with `ctx.purge`, and the scheduled job with `ctx.purge_later`, as before. In a room's callback, `room.` is `ctx.`. A function of your own that takes one of the old types takes the new one, or the part it uses.
- A closure takes the context, `|ctx| async move { … }`, and for `Api::post` and a webhook the context and the body, `|ctx, body| async move { … }`. Neither needs types. For a page, write its kind on the path: `Page::at("/products", |shared: Shared| …)` is `Page::at(shared("/products"), |ctx| …)`, and in the same way `bundled(…)`, `per_member(…)` or `per_member_bundled(…)`, with `use hermet::shared;`. A page that reads the site's language takes them from `site.routes()`. A closure given to `App::consumer` names the type of its message, `|ctx, job: Notify| async move { … }`. A closure given to `Form::at` needs no types on a site without languages, `|ctx, form| async move { … }`. On a site with languages it says whether it reads the language ([Languages of a site](#languages-of-a-site)): `Form::at(routes.form("/contact"), |ctx, form| …)` reads it, and `Form::at("/newsletter", |ctx: context::Form, form| …)` does not.
- `Form::with_context`, for a handler that takes `context::Form<Lang>`, is now `Form::at`. The handler's signature does not change. In its body, `ctx.shared()` was a `Shared` and is now a `&Shared`, as above.

`hermet::SetRefused::NotSignedIn` is now `hermet::SetRefused::NotLoggedIn`, as the names in Hermet follow login and logout. Change it in code of your own that names it.

<a id="upgrading-api-routes"></a>Who may call an API, and who gets its answer, is now written on its path ([Forms, APIs, and cache purge](#forms-apis-and-cache-purge)). `.only_for(…)` after an API, `App::download` and `Download` are gone, with no version in between that takes both forms. In the manifest:

| In 0.13.0 | In 0.14.0 |
|---|---|
| `.api(Api::get("/x", f).only_for([EDITOR]))` | `.api(Api::get(only_for([EDITOR], "/x"), f))` |
| `.api(Api::post("/x", f).only_for([EDITOR]))` | `.api(Api::post(only_for([EDITOR], "/x"), f))` |
| `.download(Download::private("/x", f))` | `.api(Api::get(logged_in("/x"), f))` |
| `.download(Download::private("/x", f).only_for([EDITOR]))` | `.api(Api::get(only_for([EDITOR], "/x"), f))` |
| `.download(Download::public("/x", f).cache(…))` | `.api(Api::get(shared("/x"), f).cache(…))` |
| `.download(Download::public_file("/x", f).cache(…))` | `.api(Api::get(shared("/x"), f).cache(…))` |
| `.download(Download::bundled("/x", f).until_deploy())` | `.api(Api::get(bundled("/x"), f).until_deploy())` |

- `use hermet::{bundled, only_for, shared, logged_in};` are the four functions. `.limit(…)`, `.tags(…)` and `.not_found_ttl(…)` stay where they were.
- **The compiler names the new form.** For `.only_for(…)` after an API and for each function of `Download`, the message shows how the line is written now. A handler that still takes the old arguments is an error of its own beside it.
- **Pages and forms do not change**: `Page::at(…).only_for([…])` and `Form::at(…).only_for([…])` stay as they are. So does an API with a path alone and no `.only_for(…)`.

What changes in the handler and in its answer:

- **`ctx.session()` is a `&Session`** in an API at `only_for(…)` or `logged_in(…)`, where the session was an `Option<Session>` after `.only_for(…)`. Remove the `.ok_or(Reject::Login)?`: Hermet answers a guest before the handler.
- **A GET API for some member types returns its JSON as `Text::json(&value)?`**, and its handler a `Result<Text, Reject>`. Returning the value itself is for a path alone.

  ```rust
  // 0.13.0, with .only_for([EDITOR]) after the API
  pub async fn reports(deps: GetDeps, _session: Option<Session>, _query: Query) -> Result<Vec<Report>, Reject> {
      Ok(all_reports(deps.bindings()).await?)
  }
  // 0.14.0, at only_for([EDITOR], "/x")
  pub async fn reports(ctx: context::LoggedInApiGet) -> Result<Text, Reject> {
      Ok(Text::json(&all_reports(ctx.bindings()).await?)?)
  }
  ```

- **`None` of an `Option<Text>` or an `Option<File>` is a 404.** A handler that returned an `Option<Report>` answered `null` with 200 when it was `None`. To keep that, give the `Option` itself to `Text::json`:

  | The handler returns, with `report: Option<Report>` | When it is `None` |
  |---|---|
  | `Ok(Text::json(&report)?)`, as in 0.13.0 | 200, `null` |
  | `Ok(match report { Some(report) => Some(Text::json(&report)?), None => None })` | 404 |

- The body, the statuses and `Content-Type: application/json` of such a JSON answer stay as they were. It also carries `Content-Security-Policy: default-src 'none'; sandbox` now, as every GET response at `logged_in(…)` and `only_for(…)` does.
- An `Api::post` returns `Json<T>` as before. One whose handler begins by refusing a guest can go to `logged_in("/x")` and take `context::LoggedInApiPost`: a guest is then answered 401 before the body is looked at.
- What was a `Download` returns what it returned (`Option<Text>`, `Option<File>`), and may now also return a `Text` or a `File` without the `Option`. Its URL, headers and cache do not change, and neither do its statuses, with one exception: a query that cannot be decoded (`?q=%zz`), ignored before, is a 400 at `logged_in(…)` and `only_for(…)`, after the 401 and the 403. A handler there also has `ctx.query()`.

A limit on a WebSocket route with a `{name}` in its path now counts for the route. This changes no code and stops no build, so review the limit you set on such a route before you deploy:

| `.limit(…)` on `"/rooms/{room}/ws"` | In 0.13.0 | Now |
|---|---|---|
| `per_route()` | One count for each room | One count for all the rooms together |
| `per_client()` | One count for each client in each room | One count for each client, for all its rooms together |

- **The same number is reached sooner, and a handshake over it is a 429.** With 3 a minute and `per_route()`, three visitors in three rooms use it up for everyone, where each room had 3 of its own. With `per_client()`, one user who opens several rooms, or whose pages connect again after a deploy or a lost network, uses one count for all of them.
- Set the number for the whole route: for `Limit::brake`, the binding's `.simple(limit, period)` in `cloudflare.rs`; for `Limit::exact`, the number in the manifest. A limit for each room cannot be declared.
- `Limit::brake` and `Limit::exact` change in the same way. An exact count of such a route starts at 0 with the upgrade, in the middle of its window.
- A WebSocket route without a `{name}` in its path does not change, and neither does a form or an API.

**Upgrading from 0.12.0.** Language support is opt-in. If a test builds a page in isolation and Rust cannot infer its language type, write `let page: Page = Page::at("/", load).until_deploy();`. Passing the page to `App::page` normally supplies the type.

A site names the version of Hermet it builds with in its `Cargo.toml`, as `hermet new` wrote it: `hermet`, `hermet-build` and `hermet-config` at a tag of this repository, and `worker` at a commit of workers-rs. A new release of Hermet does not change a site by itself. To move a site to it:

```sh
cargo install hermet-cli --version X.Y.Z --locked   # 1. the hermet command of the new version
cd my-site
hermet update                                       # 2. the site's dependencies on Hermet, to that version
                                                    # 3. read the release notes (below)
hermet check --full                                 # 4. then hermet build
```

1. **Install the new `hermet` command.** `hermet --version` shows the one installed.
2. **Run `hermet update` in the site.** It sets the site's dependencies on Hermet to what `hermet new` of that `hermet` writes, and prints each line it changed with the old and the new value, then what to do next. `hermet update --plan` (or `--dry-run`) prints the same lines and writes nothing. `--dir <site folder>` names a site in another folder.
3. **Read the release notes** of each version after the one the site was at, up to the new one: <https://github.com/toshi-kuji/hermet/releases>. When a version asks for a change in a site's code, the notes of that version say so. `hermet update` does not touch the site's code, except for the name of the Shared Renderer's entry point (below).
4. **Run `hermet check --full`, then `hermet build`.** `--full` compiles the site's Rust code with the new version, so code that the version no longer accepts is named here; `hermet check` without it does not compile, and passes such a site. Cargo downloads the new crates the first time. The warning `site.hermet_version`, which every command gave between steps 1 and 2 (the command was newer than the site), is gone.
5. **Commit `Cargo.toml` and the updated `Cargo.lock` together.** CI reads the locked version of `hermet-build` to install the matching CLI.

What `hermet update` does and does not do:

- **Every `Cargo.toml` of the site**: the packages of the workspace the site is in (a render package for static generation among them) and the workspace's root (`[workspace.dependencies]`). A dependency is read where Cargo reads dependencies (`[dependencies]`, `[build-dependencies]`, `[dev-dependencies]`, the same under `[target.<…>]`, and `[workspace.dependencies]`; not a table of the site's own such as `[package.metadata.dependencies]`), as a line (`hermet = { … }`, also when the braces span several lines), as dotted keys (`hermet.git = "…"`, `hermet.tag = "…"`), as a table of its own (`[dependencies.hermet]`), or under another name (`package = "hermet"`). Another crate taken from this repository (`hermet-syntax`, say) is moved with the three. Only the value of the tag or the commit is replaced: comments, order and spacing stay, and so do the file's permissions.
- **All of them or none.** Every line is decided before a file is written. A dependency that is not as `hermet new` wrote it is named, with its file and line and the form that was expected, and nothing is written anywhere: a path (`hermet new --hermet-path`), a branch, a commit, another repository, a version from a registry. Change those by hand. The lines found are also compared with what Cargo reads (`cargo metadata --no-deps`): a dependency on Hermet that Cargo reads in a file and the command cannot place there (a form it does not read) stops it the same way, so nothing is left behind at the old version.
- **File permissions on Unix.** `hermet update` creates each temporary file with access limited to its owner (`0600`). Before replacing the original, it gives the new file the original's permissions.
- **Not to an older version.** A site at a newer tag than the `hermet` that is run is not moved back: the message gives the install line of the newer `hermet`.
- **The notes for AI coding agents follow.** The notes that `hermet new` or `hermet agents` wrote say how a site of their version is written. The ones of an older version are replaced with the ones of the `hermet` that is run, in the same step as the `Cargo.toml` files (all written, or none). They are looked for in every file under the site folder, to its depth (`AGENTS.md`, `CLAUDE.md`, `.github/copilot-instructions.md`, whatever the name), and only what is between their two lines is replaced. Notes whose text was changed are yours: each is named with its file and line and kept, and the update goes on. See [Notes for AI coding agents](#notes-for-ai-coding-agents-hermet-agents) for what is searched and what is kept.
- **The entry point of the Shared Renderer gets its new name.** A `src/lib.rs` that is still exactly as a released `hermet new` wrote it, with the old name `Renderer`, is changed in the same step (all written, or none). Any other file that has the old name is kept, byte for byte: the command prints its path, each line and the edit, and the update goes on. A file that already has the new name is not changed, and nothing is said about it.
- **No network and no build.** It reads the site's Rust files, reads and writes the `Cargo.toml` files, the files that hold the notes and the `src/lib.rs` above, and nothing else. `Cargo.lock` follows at the next build or `hermet check`, when Cargo resolves the new tag. If the site also depends on a crate that the new Hermet needs at a newer version, Cargo may keep the site's locked version and stop. For example, if Cargo reports a conflict with `serde_json` locked to `1.0.140`, run `cargo update -p serde_json@1.0.140` in the site folder, review the change to `Cargo.lock` and retry the check or build.
- **A site already at the command's version** is told so, and nothing is written. That is said after the notes were looked at: a site whose dependencies are at the command's version and whose notes are older gets the new notes.
- Exit codes: 0 when the site was moved, was already there, or with `--plan` (also when notes, or a file with the old name of the entry point, were kept because their text was changed); 1 when nothing could be changed (a dependency named as above, no `Cargo.toml`, no dependency on Hermet, a file or folder that cannot be read or written); 2 for an argument it does not take.

### Notes for AI coding agents (`hermet agents`)

Hermet is new, and an AI coding agent does not know it from its training: asked to add a page, it writes what it knows from other frameworks. The notes are a short text for an agent that works on a Hermet site: the rules that differ (a page is a template, a type and a `load`; routes are in the manifest; pages can also come from a folder of Markdown; what a page's `load` receives; what a Server Island and a Client Island are for; the configuration is `cloudflare.rs`), the commands, and when to read the whole guide (`https://hermet.build/llms-full.txt`).

```sh
hermet new my-site                   # writes the notes to my-site/AGENTS.md
hermet new my-docs --template docs   # the notes, and after them what is true of that site
hermet agents > AGENTS.md            # a site that has none
hermet agents >> CLAUDE.md           # into a file the site keeps for another agent
```

- **`hermet new` writes them to `AGENTS.md`**, and `hermet agents` prints the same text on standard output. It writes no file and takes no argument: where the notes go, and under which file name, is yours to choose.
- **Two lines stand around the notes.** The first names them and the version of the `hermet` that wrote them (`<!-- hermet agents, X.Y.Z -->`). The last marks where they end and carries the SHA-256 of the text between the two (`<!-- end of hermet agents, sha256 … -->`). Both are HTML comments, which Markdown does not show.
- **Write text of your own outside the two lines.** `hermet update` replaces what is between them with the notes of its version and leaves the rest of the file as it is, line endings included. `hermet new --template docs` writes there itself: after the last line, a section `## This site` says that the pages are the Markdown files of `content/`, served at `/`.
- **Notes whose text you changed are kept.** When the text between the two lines no longer has the hash its last line names, `hermet update` names the file and the line, leaves the notes as they are, and goes on with the rest. It does the same for notes without their last line, and for notes of a newer `hermet`. To take the new notes there, remove the old ones and run `hermet agents >> <file>`.
- **Where `hermet update` looks**: every file under the site folder (the folder it is run in, or `--dir`), to its depth, whatever its name. Not looked at: what a symbolic link leads to, the folders tools write (`.git`, `target`, `node_modules`, `.hermet`, `.wrangler` at any depth, and `build` directly in the site folder), files larger than 1 MiB, and files that are not UTF-8 text. Notes in a folder above the site folder (a repository that holds several sites, with one file for all of them) are not looked at: refresh those with `hermet agents`.
- **A first line counts only as a line of its own**, at the start of the line and outside a fenced code block: a file that shows the line as an example is not changed.
- The notes name the version of the `hermet` that wrote them and nothing about the site: a site that builds with another version of Hermet than the command is told so by the warning `site.hermet_version`.

**What a version number promises.** Hermet is at 0.x: a new version can change something a site uses. Until 1.0:

- **A breaking change comes in a minor version** (0.13 to 0.14), and not in a patch version (0.14.0 to 0.14.1).
- **It comes with how to change a site.** The release notes list what a site has to change, and "Upgrading from …" above has the steps.
- **An API that no longer fits is not kept for compatibility alone.** It is replaced, so that there is one natural way to write each thing.

### hermet deploy

Deploys the Worker through the Cloudflare REST API, as configured in `cloudflare.rs`. The target is mode `default`, or the mode given with `--mode <name>`. Which mode to deploy, and whether from CI or by hand, is up to you.

Neither building nor uploading uses Node.js or Wrangler (static generation renders with a program of the site's, natively).

Sites with public files (static files, Client Island JS, generated pages) can be deployed too. `hermet deploy` builds with worker-build (with the features in `cloudflare.rs`) or runs static generation; a site that builds any other way builds itself and deploys with `--no-build` (below). The samples (shop, law, guide) are deployed from GitHub Actions with a `hermet build` job and a separate `hermet deploy --no-build` job. Routes with a path are deployed too ([a path of an existing host](#a-path-of-an-existing-host)). The record of verifying that the result matches a pinned Wrangler is in [docs/verification.md](docs/verification.md#hermet-deploy).

```sh
export CLOUDFLARE_API_TOKEN=…  CLOUDFLARE_ACCOUNT_ID=…   # the token is required; for the account ID, see below
cd examples/shop
hermet check --deploy                   # can mode default be deployed with hermet deploy? (makes no API calls)
hermet deploy                           # builds and deploys mode default's Worker; prints the workers.dev URL on success
printf '%s' "$VALUE" | hermet secret put ADMIN_NAME   # set secrets after the first deploy (for Previews: --preview, see "hermet preview")
hermet session-key add                  # a new key for the cookies of sessions; the sessions there are go on (see "The session cookie and the session keys")
hermet session-key remove 1             # the new Worker version stops accepting cookies signed with key 1

# Deploying another mode: mode dev in examples/shop/cloudflare.rs (a developer's own copy)
sh tools/dev-env.sh alice          # once only (name: lowercase letters, digits, and -, up to 32 characters): creates one D1 database (loaded with the files of db/migrations/DB) and a KV namespace through the API
#  → it prints the export lines for the variables mode dev reads (SHOP_DEV_NAME and the IDs); run them
hermet deploy --mode dev
```

**Getting the token after local checks.** To deploy from a terminal without exporting the Cloudflare API token, run `hermet deploy --token-prompt`. Hermet asks on the controlling terminal with echo off. For a separate build, run `hermet build` and then `hermet deploy --no-build --token-prompt`. Both forms evaluate `cloudflare.rs` before asking. The first builds and checks the output before asking, so an account lookup that fails can now come after a successful build. The second checks the existing output against the build record first.

For automation you can use `hermet deploy --no-build --token-helper /absolute/path/to/helper`. Choose a trusted executable outside the site, installed and controlled by the deploy job. On Windows use an `.exe`. Hermet starts it directly in its own folder with no arguments or input. It must exit successfully and write only the token to standard output (1–4096 printable ASCII characters without spaces, optionally followed by LF or CRLF). The helper must exit and close standard output within 10 seconds. If it starts background processes, redirect their standard output so they do not keep the pipe open. On timeout Hermet discards the output and stops before calling Cloudflare. Hermet does not relay the helper’s output to the terminal. Do not put the token in the command line or in a script. Keep build and deployment in separate jobs and give only the deploy job access to the helper's credential source.

Both options also work with `d1 migrate`, `session-key add`, `session-key remove` and `secret put`. Pipe the secret value to `secret put` as usual. Choose one token source: unset `CLOUDFLARE_API_TOKEN` and `CF_API_TOKEN` when using either option. If the chosen source fails, the command stops without calling Cloudflare. With neither option the environment variable and the existing account selection timing still apply. Delaying input does not isolate processes running as the same user. Use trusted site code and tools.

For a split deployment, use the same site and mode in both jobs. Give the token only to the deploy step.

```sh
# Build job, without CLOUDFLARE_API_TOKEN
hermet build --mode dev
```

Hand over `build/`, `.hermet/public` and `.hermet/build-record.json` to the deploy job.

```sh
# Deploy step, with CLOUDFLARE_API_TOKEN
hermet deploy --mode dev --no-build
```

- The account is chosen in the same order as the pinned Wrangler (4.172.1): `Config::account_id` in `cloudflare.rs` → the `CLOUDFLARE_ACCOUNT_ID` environment variable → the account visible to the token, if there is exactly one. With two or more, none, or a list that cannot be read to the end, it stops without choosing. It prints which source was used at the start. GitHub Actions Variables (`vars.…`) become environment variables only if you list them under `env:` in the workflow (for example `CLOUDFLARE_ACCOUNT_ID: ${{ vars.CLOUDFLARE_ACCOUNT_ID }}`).
- Before writing anything to Cloudflare, `deploy`, `secret put` and `session-key` run the same checks as `hermet check --deploy` (for that mode) and write nothing if there is a problem. (Only when the account is looked up from the token is a GET that lists accounts sent first; a missing `cloudflare.rs` or a Wrangler configuration file next to it stops even before that.) `secret put`, `session-key` and `deploy --no-build`, which do not build, skip the build-related checks.
- `secret put` reads the value from standard input and never prints it. When it fails, it prints the HTTP status and the numeric error codes of Cloudflare's API, and none of the text the API answered: an answer can repeat the value, so its message is not shown, and the value does not get into a terminal's history or a CI log that way.
- **Error codes Hermet explains.** When Cloudflare refuses a Worker upload, `secret put` or `session-key add` with a code whose cause and fix Hermet knows, the failure is followed by a line of Hermet's own: `code <n>: <what happened and what to change>`. The meaning of each code is the one Cloudflare's documentation gives ("Errors" and "Limits"). A line is chosen by the numeric code alone, and what it adds is what Hermet sent (the size of the modules, the name and size of the largest variable), never text of the answer or a secret's value: so it is printed also where the answer is not shown (an upload that carried a new session key, `secret put`). For an upload, it takes the place of the line that says to run the same command again, since it says what to change first. Other codes, and other steps, print the status, the code and, where it can be shown, Cloudflare's message, as before.
  - `10000` (upload): the token may not upload the Worker. The line names the permission, `Workers Scripts: Edit`.
  - `10021` (upload): the code that runs as the Worker's modules are loaded failed when Cloudflare checked the upload: an error thrown there, more than 1 second of CPU time, or more than 128 MB of memory.
  - `10027` (upload): the Worker is larger than 64 MiB uncompressed (every plan; the public files do not count). The line gives the size of the modules sent and the largest one.
  - `10035` (upload, `secret put`, `session-key add`): another change of the same Worker ran at the same time. Run the command again once it has finished.
  - `10037` (upload): the account has as many Workers as its plan allows (100 on Workers Free, 500 on Workers Paid).
  - `10054` (upload, `secret put`, `session-key add`): a variable or secret is larger than 5 KB. For an upload, the line names the largest variable from `cloudflare.rs` and its size as a clue: it says to make that variable smaller only when it is over 5 KB, and otherwise to check the sizes of the Worker's secrets (it prints no value). For `secret put`, it says to make the value smaller, and that a credential that cannot be made smaller belongs in a secret manager suited to it, not in KV, D1 or R2: people and tools that can read the site's data could read it there.
  - `10055` (upload, `secret put`, `session-key add`): the Worker would have more variables and secrets than Cloudflare takes (64 on Workers Free, 128 on Workers Paid, the two counted together).
  - `100402` (upload, the Durable Object classes) has the lines of its own below.
- **The session key.** A site that enables sessions gets its first key with the Worker upload if it has none ([the session cookie and the session keys](#the-session-cookie-and-the-session-keys)); the deploy says so in one line, without the value. `session-key add` fails the same way as `secret put`: the status and the codes only. When the upload carries a new key, the deploy prints none of the API's response text, even on success. A response could repeat what was sent. On failure the deploy shows the status and error codes. On success or refusal, the deploy names only Durable Object classes declared in `cloudflare.rs` for the selected mode and Hermet's own classes. For a Worker that exists, the deploy points to `hermet session-key add`: it adds the key as a secret, which deploys a new version of the Worker with the code it has now, and the deploy after that carries no key and shows the API's message in full.
- The steps are: build → (with public files) public-directory check → the account's queues are read and, for sites using sessions or builds that do not report session use, the Worker's secret names are read in parallel → static file upload → the Worker is removed from the queues declared as detached (concurrently) → Worker upload (JS and Wasm as separate modules, not bundled; with it, Cloudflare creates, renames and deletes the Durable Object classes as declared, and a Worker without a session key gets its first one if the site uses sessions or the build does not report session use) → in parallel: cron triggers, the declared queue consumers attached or updated, and custom domains (only when the mode names any) → routes: the missing ones are added, then the ones declared as detached are removed (only when the mode names any) → `workers.dev` and preview URL settings (on a new Worker that gets them by default: right after the Worker upload; on a Worker that exists: only when they change or `cloudflare.rs` decides both). Because cron triggers, queue consumer attachments/updates, and custom domains run concurrently after the Worker upload, any of those changes can take effect even if another step in the same wave fails (and multiple queue detaches can take effect concurrently before the Worker upload); otherwise `workers.dev` and preview URL settings run only after all of them succeed.
- **Queues: a deploy attaches what is declared, and removes only what is declared as detached** (`triggers::queue(…)`, `triggers::queue_detached(…)`; see [Queues](#queues-background-jobs-and-retries)).
  - The account's queues are read first, for every mode (one call for each 100 queues). The deploy stops there, with nothing written, when a queue the mode sends to or receives from or a dead letter queue is not in the account (`hermet deploy` creates none), when a queue it receives from has a consumer that is not this Worker, or when this Worker is the consumer of a queue the mode names neither with `triggers::queue(…)` nor with `triggers::queue_detached(…)`.
  - The last one is the case of a `triggers::queue(…)` that was taken out, and of a consumer attached in the dashboard or by another tool. The deploy does not remove it (it cannot tell who attached it) and does not go on (the new Worker would receive from a queue it may have no consumer for, and `hermet::queue` retries every message of such a queue until it is moved to the dead letter queue or dropped). It names the queue and asks for one of the two lines. A site that handles such a queue in its own `#[event(queue)]` declares it with `triggers::queue(…)`.
  - When the list cannot be read: a mode that names a queue stops. A mode that names none is deployed, and the result says that the queues were not looked at.
  - The Worker is removed from each queue of `triggers::queue_detached(…)` on which it is the consumer, before the new Worker is sent: the Worker that is live until then still handles that queue's messages, and the new one may not. From then on the messages wait in the queue (Cloudflare keeps them for the queue's retention). A queue named there on which the Worker is not the consumer, or that is not in the account, changes nothing.
  - The declared consumers are attached after the Worker is sent, so the Worker that receives has the handler. One the Worker has already is replaced by the declared settings: a setting the mode leaves out is left out of what is sent, and Cloudflare sets it back to its default; a dead letter queue the mode no longer names is taken off the consumer (run against Cloudflare on 2026-12-09: after a deploy without `.max_retries(2).dead_letter_queue(…)`, the consumer had `max_retries` 3 and no dead letter queue).
  - Another Worker's consumer is never changed or removed.
  - The token: by the description of Cloudflare's API, a token that may edit Workers scripts (which a deploy needs already) may also read the account's queues and attach and remove a consumer; the account permission "Queues" (Edit) is accepted for the same calls. This was read from the API's description. The deploy was run against Cloudflare with a token whose permissions could not be read from the run, so which permission it used is not confirmed.
- **The token is checked before anything is written.** After the build and the local checks (the same with `--no-build`, `--token-prompt` and `--token-helper`), `hermet deploy` reads the Worker's `workers.dev` setting. If Cloudflare refuses that read, the deploy stops with `Failed: token (…). Nothing was written to Cloudflare`. The message says whether the token itself is not valid (mistyped, deleted, disabled or expired) or the permission is missing.
  - **What a deploy needs**: `Workers Scripts: Edit` on the account. By Cloudflare's documentation, the bindings to D1, KV and R2 take no permission of their own at a deploy, so none is asked for (`hermet d1 migrate` does need D1 edit permission, and with `--preview` also `Workers Scripts: Read`). Adding or removing a custom domain also takes `Workers Routes: Edit` on its zone. A mode with routes takes `Workers Routes: Edit` and `Zone: Read` on the zone of each.
  - **Custom domains.** On a Worker that exists, the plan of the domains is read here too, so a domain that cannot be attached stops the deploy before the upload. For the zone of each domain to be added, the deploy tries to read the Workers routes. If it cannot, it prints a line that starts with `Token:`, names the permission, and goes on.
  - **What this does not tell**: a token that may read and not write passes. The first write is then refused, and the message names the permission. When the check cannot be answered (a network failure, an error at Cloudflare), the deploy goes on as it did before.
  - Which permission each call takes was read from Cloudflare's documentation on 2026-12-30, and the check was run against a mock of the API. On Cloudflare, a deploy to an account the token cannot use was stopped before any write the same day. Tokens of limited permissions were not tried. `hermet check --deploy` calls no API and does not look at the token.
- **Durable Objects: the classes go with the Worker upload, and Cloudflare carries out what they say** (`Worker::exports`; see [Durable Objects](#durable-objects-state-in-one-place)).
  - After the build and before anything is sent, the declared classes are compared with what the built Worker exports (`build.durable_object_export`). A mismatch stops the deploy: Cloudflare would refuse the upload.
  - The upload carries the classes in its `exports`, with the Gate and the Shared Renderer, and each binding as a `durable_object_namespace`. No `migrations` are sent.
  - Cloudflare's answer says what it did, and the deploy prints it as soon as the upload is taken, under `Worker uploaded. Durable Object classes (in effect from this upload on, also if a later step fails):`: the classes created, renamed (the objects and their data are the new class's) and deleted (with their objects and their data), Cloudflare's warnings and notes, and the entries that can be removed from `cloudflare.rs`. **If the upload carried a new session key, the deploy uses local class names only.** It checks both sides of a rename separately and hides any name it does not recognize. It counts warnings and notes without printing their text. It names known entries that can be removed and counts the rest. Deletions with their data are still reported before a later step (the cron triggers, a queue, a domain) can fail. Running the command again completes the steps without changing the classes a second time.
  - When Cloudflare refuses the classes (HTTP 400, code 100402), no new Worker is published and nothing is created, renamed or deleted. The deploy prints `Failed: Worker upload. Cloudflare refused the Durable Object classes, and no new Worker was published`, one line per class with Cloudflare's reason, and the steps already applied (static files are uploaded before the Worker). For a class that exists at Cloudflare and that the mode declares in no form, the line says the two ways out: declare it with its storage, or declare it deleted.
  - Run against Cloudflare's API on 2026-12-11 with a Worker made for it (a Free plan account): a class is created by the first upload that declares it, its number is still there after the next upload and after a rename, a deletion removes the data (the class declared again starts at 0), and each of the three mismatches above is refused with nothing changed. `hermet deploy` itself is checked against a mock that gives those answers, and `examples/counter` was deployed with it the same day: the first deploy created the class, 20 forms sent at once were all counted, and the number was still there after a second deploy of the same declaration.
- **Install the matching CLI in CI.** In your site's repository, use [these GitHub Actions steps](docs/ci-examples/README.md#install-the-cli-in-your-own-repository) in each job that runs `hermet`. They read the version of `hermet-build` with `cargo metadata --locked` and cache `hermet-cli` by version. An update then needs no edit to the workflow.
- **To build and deploy in separate jobs, use `hermet build` and then `hermet deploy --no-build`.** `--no-build` neither builds nor runs static generation. It takes the artifacts `hermet build` left (the folder of `main` (`build/`), `.hermet/public`, and the build record `.hermet/build-record.json`), checks that they are what the record describes for that mode and its configuration, runs the same checks (configuration, public directory, presence of the Worker files), and deploys them. If something is missing or does not match, it stops before calling the API. The record is written only by a build whose Worker completed its manifest ("`hermet build` starts the Worker it has built once" under [CLI](#cli-hermet-new-hermet-check-hermet-build-hermet-dev-hermet-deploy)); one written by an earlier `hermet`, which did not check it, is not taken, and neither is a development build of `hermet dev`. In the deploy job, Hermet skips the site's build scripts (including `build.rs`) and static generation. It still evaluates `cloudflare.rs`, so use a configuration you trust. Neither worker-build nor Node.js is needed.
  - Hermet cannot know which commit the artifacts were built from. Hand over the `build/`, `.hermet/public` and `.hermet/build-record.json` of one `hermet build` together.
  - By default, GitHub Actions `upload-artifact` excludes folders whose names start with `.` (`.hermet/public`). Set `include-hidden-files: true` and list the build outputs above explicitly. Keep the rest of `.hermet/` out of the artifact. See the [deployment examples](docs/ci-examples/) for staging and environment setup.
- Observability settings (`Worker::observability`) are included as is in the Worker upload settings, the same as Wrangler 4.172.1.
- <a id="settings-that-a-deploy-keeps"></a>**Settings that a deploy keeps.** Limits (CPU time and subrequests), Observability (Workers Logs, Traces and Issues), Logpush, Placement and Tail Workers stay as they are on a Worker that exists when `cloudflare.rs` does not set them. You can set them in the Cloudflare dashboard and need to add nothing to `cloudflare.rs`. An upload removes what it leaves out, so the deploy reads the current values and sends them back. Other settings are not read or sent back this way.

  | In `cloudflare.rs` | New Worker | Worker that exists |
  |---|---|---|
  | Written | As written | As written |
  | Left out | Cloudflare's default | Stays as it is |

  - The CPU limit and Observability can be written. For the CPU limit, see [below](#the-cpu-limit). `.observability(…)` replaces the whole setting, and its fields are not merged with the current ones. To turn Observability off, write `.observability(Json::obj([("enabled", false.into())]))`. Taking the line out leaves the setting on.
  - The result says what was kept, and what the CPU limit and `.observability(…)` in `cloudflare.rs` changed. A Worker without these settings gets no such lines.

    ```text
    CPU limit: 50 ms (preserved)
    Tail Workers: log-reader (preserved)
    Workers Issues: enabled → disabled (not in .observability in cloudflare.rs)
    ```

  - The values are read before anything is written, and again after the static files are sent and before the Worker is removed from a queue. If the first read fails, nothing is written. If the second fails, the static files may already be on Cloudflare, but the queues and the Worker are not changed. **A change you make between the second read and the upload can still be overwritten**, so do not change these settings while a deploy runs.
  - Limits and Placement are read from the versions that serve production. During a gradual deployment, if they are not the same in every version, the deploy stops and names the versions. Finish the gradual deployment first. If only the CPU limit differs, you can also write `.cpu_ms(…)` or `.cpu_ms_default()`.
  - Placement is kept as Smart Placement, a region, an HTTP host or a TCP host. The deploy stops at any other form, and names it, because it could not keep it.
  - These reads are sent up to three times when the connection fails or times out, or when Cloudflare answers 502, 503 or 504. On 429, the deploy waits as long as `Retry-After` says, up to 60 seconds. If Cloudflare asks for longer, it stops. Any other failure stops it at once. Nothing that writes is sent again automatically.
  - With `.observability(…)` on a Worker that had the setting, one more read after the upload finds what changed. If that read fails, the deploy goes on and prints a warning: the Worker was updated, and only this check is missing.
  - Wrangler (4.177.0) differs: it sends only what its configuration file has, so these settings are removed when the file leaves them out.
- <a id="the-cpu-limit"></a>**The CPU limit** is the most CPU time one invocation of the Worker may use. Waiting for a `fetch`, a database or a KV read is not CPU time. Set it on the Worker in `cloudflare.rs`, in milliseconds:

  ```rust
  Worker::new("my-site").cpu_ms(50)
  ```

  | In `cloudflare.rs` | New Worker | Worker that exists |
  |---|---|---|
  | Neither | Cloudflare's default | Stays as it is |
  | `.cpu_ms(50)` | 50 ms | 50 ms |
  | `.cpu_ms_default()` | Cloudflare's default | The limit set on the Worker is removed, and Cloudflare's default applies |

  - Taking `.cpu_ms(…)` out does not remove the limit. Write `.cpu_ms_default()` for that.
  - The last of the two that is written holds. A mode can change what a function shared by the modes sets.
  - Neither changes the limit on subrequests.
  - `hermet check` takes 1 to 300,000 (five minutes).
  - The result names a change: `CPU limit: 50 ms → 100 ms (.cpu_ms in cloudflare.rs)`.
  - During a gradual deployment, either one decides the limit, so versions that differ only in it do not stop the deploy.
  - [Previews](#hermet-preview) get the limit written in `cloudflare.rs`. They do not get one that is set only on production's Worker.
  - Cloudflare's own limits hold beside it ([Cloudflare's documentation](https://developers.cloudflare.com/workers/platform/limits/#cpu-time), January 2027). On Workers Free, an invocation gets 10 ms. On Workers Paid, the default is 30 seconds and the most is 5 minutes. A cron trigger that runs at intervals of one hour or more has a separate limit of 15 minutes. We have not checked whether Cloudflare takes `.cpu_ms(…)` on Workers Free.
  - A request that goes over the limit ends with Cloudflare's error 1102. Cloudflare allows a Worker to go over it now and then, and stops one that keeps doing so.
  - **It limits one invocation and not what your account spends.** Many requests can still add up to a large bill.
  - `hermet dev` and `wrangler dev` do not apply it. Look at the CPU time of the deployed Worker before you choose a low value.
- How the build runs depends on the site's configuration.
  - No public files: `worker-build` is started directly, with its arguments passed as a list (no command interpreter in between).
  - Public files without static generation (sites like `examples/shop` that serve Client Island JS from Static Assets): `worker-build` writes to `.hermet/public`, and its contents go through the same checks as static generation (the same as `hermet-check-public`).
  - Static generation (`Build::prerender()`): the generation function (`hermet_build::prerender::generate_resolved`) is called (the build happens inside it, then the render program runs). The whole of `.hermet/public` after applying goes through the same checks.
  - If the build, generation, or a check fails, nothing is written to Cloudflare. (With a token from the environment, the account lookup can send a GET before the build.)
- Static files are uploaded with the same procedure as the pinned Wrangler (4.172.1): send the file manifest (each name is the first 32 hex digits of the BLAKE3 of the base64 content plus the extension), then upload only the files Cloudflare does not have yet, in the buckets it returns (authenticated with the JWT received when the manifest was sent). The completion token received at the end, and the contents of `_headers` and `_redirects` from `.hermet/public`, go into the Worker upload settings (files such as `_headers` are not uploaded themselves). If the upload fails, the Worker is not uploaded (no new version is published). Failed buckets are not retried (running the same command again uploads only the files still missing).
- The public directory is always `.hermet/public`; of its settings, `html_handling` and `not_found_handling` can be set (`Worker::assets`; a site with static generation keeps the default `html_handling`), and the name the Worker reads the files by is an `env` entry (`.env("ASSETS", bindings::assets())`). `.assetsignore` is not supported yet.
- Content types are determined with the same table as the pinned Wrangler (1,239 mappings generated from the mime table bundled with Wrangler; `crates/hermet-cli/tools/gen-mime.mjs`). An extension not in the table is sent without a type, as Wrangler does.
- If `.hermet/public` contains a Pages `_worker.js` at its top level (file or folder), it stops before starting the upload (so that server-side code is not served as a static file; Wrangler stops in the same case). If `_headers` or `_redirects` cannot be read (not UTF-8, for example), it also stops before writing to Cloudflare. If only a later step fails, it prints which steps were applied (including any custom domains already removed) and which failed and exits with code 1. Running the same command again completes the deploy.
- **The `workers.dev` address and the preview URLs** follow these rules at every deploy. What you write with `.workers_dev(…)` and `.preview_urls(…)` holds. What you leave out never turns on an address that is off on a Worker that exists:

  | In `cloudflare.rs` | `workers.dev` | Preview URLs |
  |---|---|---|
  | Neither | Stays as it is. On for a new Worker | Stay as they are. On for a new Worker |
  | Neither, with a domain or a route | Off | Off |
  | `.workers_dev(false)` | Off | Off |
  | `.workers_dev(true)` | On | Stay as they are. On for a new Worker, and off for a new one with a domain or a route |
  | `.preview_urls(…)` as well | As in the rows above | As written |

  - A preview URL shows one uploaded version, and it runs with the bindings of production. `.workers_dev(true)` does not ask for these.
  - **A domain that you attached in the dashboard** is not known to `cloudflare.rs`, so both addresses can be on beside it. WAF rules, rate limits and an Access application for that domain do not apply there. The deploy warns and names the domain. To close them, write `.workers_dev(false).preview_urls(false)`. A route made in the dashboard is not looked for.
  - **`disabled (as before; cloudflare.rs does not set it)`** in the result means that the deploy left the setting off. Write `.workers_dev(true)` or `.preview_urls(true)` to turn it on. A warning says so when the deploy knows of no other address of the Worker.
  - If Cloudflare does not say what the Worker has now and `cloudflare.rs` leaves it out, the deploy stops before it writes anything.
  - On a Worker that exists, a setting that stays as it is is read again at the last step, so a change you make in the dashboard while the deploy runs is kept. When nothing is to change, nothing is sent. Cloudflare takes the two settings together, so a change in the moment between that read and the write can still be lost. Write both settings to have them decided by `cloudflare.rs` alone.
  - Wrangler (4.177.0) differs: without `workers_dev` and routes, it turns `workers.dev` on again at each deploy, and the preview URLs went on with it (checked against Cloudflare's API on 2027-01-01).
- **A domain of your own** is set with `Worker::domains`, the `domains` of Cloudflare's `cloudflare.config.ts`: `Worker::new("my-site").domains(["example.com", "www.example.com"])`. Each entry is a host name of a zone in the same Cloudflare account.
  - A deploy makes the Worker's production domains this list: a name in the list is attached (Cloudflare makes its DNS record and certificate), and a name the Worker had and the list does not have is removed. The change is asked for first, in a call that writes nothing. Then the new names are attached one by one, and after them the others are removed one by one. A deploy that changes none writes none. The result names both (and if a concurrent or later step failed, the removed hostnames are still printed with the failure, since a retry will no longer see them).
  - **A domain that you attach in the dashboard while the deploy runs stays.** The deploy removes only domains that were to be removed before the upload, and reads once more what each serves right before. One that was attached in between is named in the result, also when a step fails, and the next deploy removes it unless the list has it. If the use of a domain to be removed was changed, the deploy leaves it and stops. (Wrangler sends the whole list instead, which removes every domain that is not in it.)
  - Without the call, or with an empty list, a deploy changes no production domain: what was attached in the dashboard stays.
  - With a domain, the `workers.dev` address and the preview URLs are off if neither setting is written. `.workers_dev(true)` turns on the first and leaves the second as the table says. `.preview_urls(true)` turns on the second.
  - A name that is another Worker's custom domain, or that has a DNS record of its own, is not taken over: the deploy stops and says which. For another Worker's domain, on a Worker that exists, it stops before anything is written. On a Worker's first deploy (except for a name in `.preview_domain_detached`, which is checked first), when a name is taken in between, and for a DNS record (Cloudflare reports one only when the name is attached), it stops at this step. Neither `workers.dev` nor the preview URLs are changed (the domains come first, so a site that answers at `workers.dev` keeps that address when its first domain cannot be attached). No override is sent to Cloudflare, so a name taken by another Worker in the meantime is refused by Cloudflare too; the domains attached before it stay, and are named with the failure. (Wrangler asks before it takes a name over, and takes it over without asking when no one is at the terminal.) When it stops at this step, the Worker itself is already uploaded.
  - What an attached domain serves (production, Previews or both) is not changed. A domain in the list that serves Previews too keeps doing so. The deploy stops, and changes no domain, when a domain in the list serves Previews alone, and when Cloudflare does not say what a domain serves.
  - A route with a path (`example.com/api/*`) is another setting: [a path of an existing host](#a-path-of-an-existing-host).
- <a id="a-domain-for-previews"></a>**A domain for Previews** is set with `Worker::preview_domain`: `.preview_domain("preview.example.com")`. Cloudflare's [Worker Previews](https://developers.cloudflare.com/workers/previews/) then answer at names under it (`fix-login.preview.example.com`). The host itself does not answer, and production does not use it (except where it [serves production already](#a-domain-for-both)). [`hermet preview`](#hermet-preview) makes them.
  - It is no production domain: `workers.dev` and the preview URLs are set as if it were not there. The same name in `Worker::domains` is an error.
  - Each of the two calls is about its own kind. With `.domains([...])` alone, a domain for Previews stays. With `.preview_domain(...)` alone, the production domains stay.
  - <a id="a-domain-for-both"></a>**A domain that serves production and Previews** (set in the dashboard) and is not in a `.domains([...])` list stops the deploy before it changes any domain: whether the Previews are to go too is not known. Name it in the list, or change it in the dashboard. Without `.domains`, or with an empty list, it stays as it is, also when `.preview_domain` names it: the host itself then goes on answering with production.
  - **To take a domain for Previews off**, put `.preview_domain_detached("preview.example.com")` in the place of `.preview_domain(...)`, and deploy. This is Hermet's own, like `triggers::fetch_detached`. Taking the line out alone leaves the domain, and the deploy says so when it has read the domains for another reason. If the domain serves production too, or is another Worker's, the deploy stops. If it is not there, nothing happens, and you can take the line out.
- Redeploying does not delete existing secrets. On success, the names of the Worker's secrets are listed.
- HTTP is built into `hermet` (no external `curl` or similar is needed). Proxies follow the environment (`HTTPS_PROXY`), and trusted CAs follow the OS certificate store (plus `SSL_CERT_FILE` on Linux).
- On all platforms, `hermet` filters the environment that child processes inherit, including those that evaluate `cloudflare.rs`, run `build.rs` or generate static pages. It removes names starting with `CLOUDFLARE_` and the names `CF_API_TOKEN`, `CF_ACCOUNT_ID`, `CF_API_KEY` and `CF_EMAIL`, regardless of case. The filter controls inheritance only.
  - On Linux, `hermet` also asks the kernel to make the CLI process non-dumpable at startup (`prctl(PR_SET_DUMPABLE, 0)`). If this succeeds, ordinary processes running as the same user cannot read the CLI's environment through `/proc`. Privileged processes may still have access. If the request fails, `hermet` warns and continues. This protection applies only to the CLI itself. It does not cover the shell or CI runner that started it.
  - On macOS and Windows, `hermet deploy` warns once on standard error before it starts a build with `CLOUDFLARE_API_TOKEN` set in the CLI environment. For interactive use, unset `CLOUDFLARE_API_TOKEN` and `CF_API_TOKEN` and run `hermet deploy --token-prompt`. For separate jobs, run `hermet build` without the token. After the build succeeds, set the token and run `hermet deploy --no-build` for the same site and mode. In CI, use separate jobs and give the token only to the deploy step.
- `tools/dev-env.sh`, which creates the storage, is a setup tool for the sample and uses `curl`, `sed`, and `awk` (the token is passed to `curl` on standard input, not as an argument). If storage with the same name already exists, it stops without creating anything.

#### A path of an existing host

A Worker can receive the requests under a path of a host that already serves something else, such as an API at `example.com/api/*`. Cloudflare calls this a route. Write it in the mode's triggers, as in Cloudflare's `cloudflare.config.ts`:

```rust
Worker::new("my-api").triggers([triggers::fetch("example.com/api/*")])
```

- **The pattern** is a host name of a zone in the same Cloudflare account, and a path. A `*` at the end matches the rest of the path, and there is no other wildcard: `example.com/api/*` matches `/api/` and `/api/users`, and not `/api`. Cloudflare compares the pattern with the whole URL, query included, so a pattern without `*` does not match a request with a query: `example.com/api` matches `/api` and not `/api?page=2`. `example.com/api*` matches all of these, and also `/apiary`. Hermet answers `/api/` with a redirect to `/api`, so if no route covers `/api`, the visitor arrives at the other site. For a whole host, use `Worker::domains`.
- **Cloudflare does not take the path off.** Without a [base path](#a-whole-site-under-a-path-base_path), write the full path in the manifest: `Api::get(…)` at `/api/users`, not `/users`. The path in the manifest is the path of the public URL.
- **Every path needs a route.** `hermet build` and `hermet deploy` stop (`deploy.unreachable_route`) when no route covers a page, form, API, file response, webhook or WebSocket route of the manifest, or a generated page. Each one is checked and named, with the path it was likely meant to be. With `example.com/api/*`, `/users`, `/api` and `/apiary/users` stop, and `/api/users/{id}` does not. A path with a parameter passes when a route covers some of its URLs.
  - The Worker also answers every path at its custom domains, its `workers.dev` address and its preview URLs. With any of these in the mode, no path stops for this. If nothing at all is under a route, a warning says so (`deploy.unused_route`).
  - A route that you made in the dashboard is not known to the check: write it in `cloudflare.rs`. An API that only another Worker calls, through a service binding, can be in a Worker of its own that has no public address: no route, no custom domain, no preview URLs, and `.workers_dev(false)`. Without a route or a domain, `workers.dev` is on by default for a new Worker, and the API would be public. `.workers_dev(false)` turns the preview URLs off too, unless you write `.preview_urls(true)`. A Worker without routes is not checked.
- **The host needs a DNS record that Cloudflare proxies.** A host that serves a site through Cloudflare has one. A deploy does not make one.
- **What it is for**: APIs, webhooks, and pages that need no other file. To put a whole site under a path, see [A whole site under a path](#a-whole-site-under-a-path-base_path): its files are then under the path too, and its manifest needs no change.
- **A page under a route needs its files under a route too.** Hermet serves Client Islands, CSS files, fonts and images at `/assets/` and `/static/` of the host the page is at, and there the other site answers. A build stops (`deploy.route_files`) when a page is under a route, the site has such files, and no route or custom domain of the same host covers them. For a generated page it looks at the files its HTML asks for (a file name in the text does not count). For a page the Worker renders, that is not known before it is rendered, so every file at these paths counts. You can add `triggers::fetch("example.com/assets/*")`, which takes that path from the other site. A Worker whose routes reach only APIs and webhooks is never stopped for this. Files in `public/` are not looked at: `/favicon.ico` under a route's host is the other site's.
- **Sessions need your consent, by host.** The session cookie (`__Host-hermet-session`, `Path=/`) belongs to the whole host, not to the route's path. Every server behind that host receives it, and pages of the other site can send requests to yours as the visitor. If the other site is a Hermet site too and has the same base path or, like yours, none, the two use a cookie of the same name, so a login on one ends the login on the other. If you trust everything that is served at the host, name it:

  ```rust
  Worker::new("my-api")
      .triggers([triggers::fetch("example.com/api/*")])
      .shared_session_hosts(["example.com"])
  ```

  Without this, a site with sessions stops (`deploy.route_sessions`) at `hermet check --deploy`, `hermet build` and `hermet deploy`, before anything is written. This also happens when you add sessions, or a route on another host, later. The check has no build, so it looks for `Sessions::kv(` in the site's code, and code of a test counts too. The build and the deploy (also with `--no-build`) go by the built Worker. A host in the Worker's own `domains` needs no consent. `shared_session_hosts` is Hermet's own setting; `cloudflare.config.ts` has none like it.
- **What a deploy does**:
  - It reads the routes of each zone before it writes anything. If another Worker has the same pattern, the deploy stops and names that Worker. It never takes a route over.
  - It adds the routes that are missing, after the custom domains, and then removes the ones declared as detached. Deploying the same routes again changes none. Cloudflare takes a moment to apply a change: in a check on 2026-12-30, up to about a minute, with the old and the new Worker answering in turn.
  - When it adds a route that shares paths with a pattern of another Worker, it says so (`Route: …`). Cloudflare gives a request to the most specific pattern that matches, so a narrower pattern keeps its requests, and yours takes them from a broader one.
  - **It removes a route only where `cloudflare.rs` says so.** A route of this Worker that is written nowhere, in the zones it read, stays and is named in the result: Hermet cannot tell who made it. A mode that names no route reads none.
  - Reading routes does not need the permission to change them, so a missing `Workers Routes: Edit` can show only at the first write. By then the Worker is uploaded. The deploy names what it did to the routes, which stays, and what it did not do. `workers.dev` and the preview URLs are not changed. Fix the cause and run the same command again.
- **To take the Worker off a route**, put `triggers::fetch_detached("example.com/api/*")` in the place of its `triggers::fetch(…)`, and deploy. This is Hermet's own, like `triggers::queue_detached`; `cloudflare.config.ts` has no such trigger. The route is removed if it is this Worker's. If another Worker has it, the deploy stops before it writes anything. If it is not there, nothing happens, and you can take the line out. The same pattern in both `fetch` and `fetch_detached` is an error.
- With a route, the `workers.dev` address and the preview URLs are off if neither setting is written. `.workers_dev(true)` turns on the first and leaves the second as the table in [hermet deploy](#hermet-deploy) says. `.preview_urls(true)` turns on the second. When only `fetch_detached` is left and the Worker has no custom domain, what is off stays off, and the deploy warns that it knows of no address of the Worker. Write `.workers_dev(true)` to turn `workers.dev` on.

#### A whole site under a path (`base_path`)

A whole site can be served under a path of a host that already has another site, such as a blog at `example.com/blog/`. Only `cloudflare.rs` says where it is:

```rust
Config::new()
    .base_path("/blog")
    .public_origin("https://example.com")
    .worker(
        Worker::new("my-blog")
            .compatibility_date("2026-11-13")
            .triggers([triggers::fetch("example.com/blog/*")]),
    )
```

The page at `/about` is then at `https://example.com/blog/about`, and the front page at `https://example.com/blog/`. The rest of the host stays with the other site. The base path is one `/` at the start and none at the end, with as many segments as needed (`/products/blog`). It is a setting of the mode, like `public_origin`: production can be at `/blog` and a staging host at the root.

**The site's code keeps the site's own paths.** `Page::at("/about")` and `<a href="/about">` stay as they are, and Hermet adds the base path where it writes a URL: in the HTML of templates and layouts (`href`, `src`, `srcset`, `action` and the others), in pages of Markdown, in `Redirect::to`, in the URLs of CSS, JavaScript, images and fonts, in canonical URLs, `hreflang` and `sitemap.xml`, and in the URL and the scope of the site's Service Worker. `ctx.url()` and the paths a page or a middleware sees are the site's, without the base path.

- **It is added once, to every path of the site.** A page at `/blog/history` of a site at `/blog` is at `/blog/blog/history`. Do not write the base path yourself.
- **A link to the other site is a full URL**: `https://example.com/about`. `/about` is this site's own page.
- **In JavaScript, write `hermet.siteUrl("/api/cart")`** ([Client Islands](#client-islands)). A plain `fetch("/api/cart")` goes to the other site. `hermet check` and `hermet build` warn about one on a site with a base path (`base_path.fetch`) and do not stop, because it can be meant.
- **HTML that is kept in D1 or KV** and shown through `TrustedHtml` follows the rule of a template: its `/about` is this site's, and gets the base path when it is shown. What is stored does not change. Write a link to the other site as a full URL there too.
- **What Hermet does not change**: the files of `public/`, JSON, the text of an email, and XML or text your code puts together (also from the HTML that `TrustedHtml::as_str()` gives, which is as it was stored or converted). In a web app manifest in `public/`, write relative URLs (`"start_url": "./"`, `"src": "icons/192.png"`). In an email or a feed, write the full URL with the base path in it.
- **A render package of its own** that writes URLs into files itself finds the base path in the environment variable `HERMET_BASE_PATH` (empty without one). HTML it renders through Hermet's templates has it already.

**The route is `example.com/blog/*`.** It must be under the base path. It does not match `/blog` without the `/` at the end, which stays with the other site. `example.com/blog*` would match it, and `/blogger` and `/blog-old` too, so Hermet does not use that form. The Worker's own addresses (`workers.dev`, a custom domain) serve the site under `/blog/` as well, and answer 404 outside it.

**Send `/blog` to `/blog/`, on the side of the other site.** Do it in the other site's own redirects, or with a redirect rule of the zone, which works whatever serves that site. In the Cloudflare dashboard, open the zone, then Rules, and create a Redirect Rule:

| Field | Value |
| --- | --- |
| When incoming requests match | Custom filter expression: `(http.host eq "example.com" and http.request.uri.path eq "/blog")` |
| Type | Static |
| URL | `https://example.com/blog/` |
| Status code | 301, or 307 while you try it |
| Preserve query string | on: `/blog?q=1` goes to `/blog/?q=1` |

Hermet does not make this rule, and its token needs no permission for it. After a deploy, `hermet deploy` opens `https://example.com/blog` and warns if it does not go to `/blog/` with its query. It is only a warning: a rule that has just been made can take a moment, and Cloudflare Access in front of the site also gives another answer.

**`hermet dev` serves the site under its base path**, at `http://127.0.0.1:<port>/blog/`. `/blog` goes there with its query, as with the redirect rule. Any other path answers 404 and says why, so a URL that misses the base path is seen before a deploy.

**Logins.** The session cookie and the cookie of a login by email code belong to the whole host, as for [any route](#a-path-of-an-existing-host), so a site with sessions names the host in `shared_session_hosts`. A site with a base path has cookie names of its own, made from the path (`__Host-hermet-session-<16 hexadecimal digits>`, and the same for `__Host-hermet-login`), so a Hermet site at `/` and one at `/blog/` do not end each other's logins. The names stay the same from deploy to deploy, and a site without a base path keeps the names it had. **This prevents accidents. It does not isolate the sites from each other**: the browser sends every cookie to every site of the host, and a page of one can send requests to another as the visitor. Cookies your own code sets need different names in the two sites as well.

**One build is for one base path**, because it is written into the files. `hermet deploy --no-build` stops when the build in place has another base path than the mode. A change of the base path also changes the names of the cookies, so the members log in again, and the HTML that was cached before is not used.

### `hermet preview`

Builds the branch you are on and puts it at an address of its own on Cloudflare, as a [Worker Preview](https://developers.cloudflare.com/workers/previews/). What production serves does not change.

```sh
export CLOUDFLARE_API_TOKEN=…  CLOUDFLARE_ACCOUNT_ID=…   # as for hermet deploy
hermet preview                          # makes the Preview of this branch, or updates it, and prints its addresses
hermet preview --name fix-login         # with a name of its own
printf '%s' "$VALUE" | hermet secret put API_TOKEN --preview                    # a secret for the Previews made from now on
printf '%s' "$VALUE" | hermet secret put API_TOKEN --preview --name fix-login   # a secret for this one alone
hermet preview list
hermet preview delete --name fix-login
```

A static site needs nothing else. A site with D1, KV, R2, queues, Rate Limiting, email or `vars` says in `cloudflare.rs` what its Previews use instead ([storage for Previews](#storage-for-previews)).

- **The name** is the Git branch. In a checkout without a branch (a pull request in CI) it comes from `GITHUB_HEAD_REF` or `WORKERS_CI_BRANCH`. If neither says it, the command asks for `--name`. The same name again updates the same Preview. Cloudflare makes the part of the address from the name, and `feature/A` and `feature-a` are two Previews.
- **Two kinds of addresses are printed**, as Cloudflare gives them: one that always shows the latest deployment, and one of this deployment alone. On a site with a [base path](#a-whole-site-under-a-path-base_path), they include it.
- **Where Previews answer.** On [a domain for Previews](#a-domain-for-previews), on `workers.dev`, or on both. `hermet preview` reads this and does not change it. If there is no address, it stops before it sends anything and says what to write. `.preview_urls(true)` opens `workers.dev` for Previews, and also for the preview URLs of production's own versions, which run with production's storage. Before the first `hermet deploy`, only `workers.dev` works, as Cloudflare takes a domain for Previews once production has been deployed. The Worker is then made without a version, with the address settings that a first deploy would give it. After a domain for Previews was added, its certificate can take some minutes. Until then, the addresses on it do not open.
- **The addresses are public.** To close them, protect their host with Cloudflare Access. Pages, forms and APIs with `cloudflare_access` answer 403 on a Preview until the same Access application covers its host. The command says so for a site that has any.
- **`X-Robots-Tag: noindex`** is on everything a Preview answers. Cloudflare adds it on `workers.dev`. On a domain, Hermet does: the public files get a rule in `_headers`, and the Worker's responses get it from a small module that is sent in front of the built Worker. Both are made when the Preview is sent, so production's build and Wasm have nothing of it. If `_headers` has 100 rules already, files without a rule do not get it, and the command says so.
- **The build is a build of `default`**, with the Previews' storage and values. It leaves no build record, and the one in place is removed first, so `hermet deploy --no-build` does not send it. Canonical URLs and the sitemap name production's address.
- **The session key** is made once for each Preview. Updates keep it, so a login goes on. Production's key is not read or used, and neither is one in the Worker's Previews settings, which every new Preview would share. Other secrets of a Preview are kept too. If production has secrets that the Preview lacks, their names are printed, with the commands to set them.
- <a id="secrets-of-previews"></a>**Secrets** are never taken from production. `hermet secret put <KEY> --preview` puts one in the Worker's Previews settings (Cloudflare calls them the Previews Base). Each Preview takes over what is there when it is made, so the Previews that exist do not change: the command prints the one to run for each of them. It can come before the first `hermet preview` and before the first `hermet deploy`: a Worker that does not exist is made without a version, as `hermet preview` does. With `--name`, the secret goes to that Preview alone, at once, without a build. The Preview must be there and have a deployment, and nothing is made for it. Production's secrets do not change in either case, and neither do the other secrets and the session key of the Preview. There is no `--mode`, as Previews are made from `default`. A name that `cloudflare.rs` gives Previews for something else is refused.
- **Who can read a shared secret.** A secret set without `--name` goes to every Preview made later, whatever branch it is of, and the code of that branch can read it and send it anywhere. Use a value made for testing, with no access to production. Do not make Previews of code you do not trust, such as a pull request from a fork, while the Previews settings have a secret that matters: leaving a secret out there and setting it with `--name` keeps it to the Previews you choose. `hermet preview` also builds the branch on the machine it runs on, with the access that machine has.
- **A binding that `cloudflare.rs` does not give** is removed at an update, and so is one (other than a secret) that the Worker's Previews settings in the dashboard would add. If one is still there after the deployment, the command fails and names it. The Preview is deployed by then, so delete it and make it again.
- **Not run in a Preview**: cron triggers and queue consumers. The command says so for a site that declares them.
- **Durable Objects** are separate by themselves, and `.preview(…)` does not name them. Each Preview has objects and storage of its own, apart from production and from other Previews. Updates keep the storage.
- `hermet preview delete` removes the Preview and its deployments. The databases, buckets and other storage named in `cloudflare.rs` stay. The same storage in several Previews is shared between them.
- The token needs `Workers Scripts: Edit`. Reading what production has takes nothing more, and a site without storage makes no such call. `default` is evaluated too, so the environment variables it requires are needed. Production's secrets are not.

What Hermet checks, and what it does not stop:

| Hermet checks it, or keeps it apart | Hermet does not stop it: it happens from a Preview too |
|---|---|
| D1, KV, R2, queues to send to and Rate Limiting namespaces are not production's | Email is sent |
| `hermet d1 migrate <BINDING> --preview` does not reach a D1 database of production | Writes to APIs and databases elsewhere. Give Previews addresses and secrets for testing |
| Each Preview has a session key of its own (the values are not compared) | Workers AI and Images are used and can be billed, and so are requests, D1 and the like |

Workers AI and Images are taken from production's configuration without being named, as no data of production is behind them:

| | `hermet dev` | A Preview |
|---|---|---|
| Workers AI | No model is called: the answers are those of `dev/ai.json`. Nothing is billed | The real model. Billed on a paid plan, beyond what is free |
| Cloudflare Images | Not resized: every width is the original. Nothing is billed | Resized. Billed on a paid plan of Images, beyond what is free |

#### Finding what uses CPU time in a Preview

Cloudflare can record which functions of a Preview use CPU time, in the dashboard (as a flamegraph or a table) or with its own CLI, `cf`. The steps are in [Profile a Preview](https://developers.cloudflare.com/workers/previews/test-and-debug/#profile-a-preview). Hermet has no command for it.

- **Send requests before and during the capture.** Capturing sends none. Use requests that run the work you want to measure: on a cache hit, the Gate and the Server Islands still run, but the shared part is not rendered.
- **Right after `hermet preview`, a capture can fail** with "No recent executions were found for this Worker". Keep sending requests and try again after a minute or two.
- **Look for the heavy route first.** In a check with an API that searched 1,500 products, every capture showed that API's route, under the name of its function in `manifest.rs`, with 82–93% of the CPU time. The functions of the standard library it used (searching strings, hashing, sorting) were there too.
- **Functions of your own may be missing.** In a release build, optimization can inline a function into its caller. The profile then does not show its name, and its time counts as the caller's. For light work, the name of the route may be missing too.
- **Heap profiles:** in our check, they did not show the memory that Rust allocated. They were empty, or had JavaScript alone.

What was measured, and a way to keep the names while you look into one function, are in [docs/verification.md](docs/verification.md#cpu-and-heap-profiles-of-a-preview).

### Canonical URLs and `sitemap.xml`

A canonical URL and a sitemap are written with absolute URLs. One Worker answers on its `workers.dev` address and on each custom domain, and only the site can say which address is the one to show. Declare it once, in the mode's configuration:

```rust
// cloudflare.rs
Config::new().public_origin("https://example.com").worker(Worker::new("my-site").compatibility_date("2026-11-13"))
```

With it, Hermet writes what it can decide from the manifest:

- **`<link rel="canonical" href="https://example.com/<path>">`** at the end of the `<head>` of every page, rendered by the Worker or generated at build time. The URL is the origin and the path the page is served at, without the query string: a page does not receive the query, so `/guide?utm_source=x` is the same HTML as `/guide`. A generated page's path is the one that is served without a redirect (`/notes/hello/` for a page written as `index.html`, `/notes/hello` for one written as `.html`).
- **`sitemap.xml`**, written by static generation with the URL of every generated page, from the same URLs the pages are written from (`.prerender()`, `.prerender_each(paths)`), so the sitemap and the pages cannot differ. It is served at `/sitemap.xml` with the headers Hermet gives XML. A URL has `<lastmod>` when the site gives the date its page last changed (below).
- **A sitemap index**, when there are more URLs than one sitemap file may hold: 50,000 URLs (the sitemap protocol's limit), or 25 MiB (26,214,400 bytes) of XML before compression: the most Cloudflare serves as one static file. The protocol allows 50 MB, and a larger file would not deploy. Then `sitemap.xml` is a sitemap index (`<sitemapindex>`) that names `sitemap-1.xml`, `sitemap-2.xml`, … with their absolute URLs on the public origin, and those files hold the URLs in the same order. Each file takes as many URLs as fit within both limits, counted from the bytes of the file as it is written. The index has no `<lastmod>`. Within the limits, `sitemap.xml` is the one file it was before, and no numbered file is written. There is no setting: the URLs are not split by language or by folder.
- **`<link rel="alternate" hreflang="ja" href="https://example.com/ja/<path>">`** for each language a page is in, on a site with languages, after its canonical URL: a generated page, and a page rendered on request whose `load` says its languages (below).

**`hreflang`, for a page generated in more than one language.** A search engine uses these links to show each visitor the page in their language. Static generation writes them into every page of `.prerender()`, `.prerender_each(paths)` and a folder of Markdown that it writes in two or more languages ([Languages of a site](#languages-of-a-site)):

```html
<link rel="canonical" href="https://example.com/ja/posts/a">
<link rel="alternate" hreflang="en" href="https://example.com/posts/a">
<link rel="alternate" hreflang="ja" href="https://example.com/ja/posts/a">
<link rel="alternate" hreflang="x-default" href="https://example.com/posts/a">
```

- Only languages the page was generated in are named, the page's own among them, in the order of the enum. Each page of a set names the same set, so the links go both ways.
- `x-default`, the page for a visitor whose language is none of these, is the page in the default language. A page that is not written in the default language has no `x-default`: no other language takes its place.
- A page written in one language only has none of these links. Neither has a page marked `.unlocalized()`, nor one whose canonical URL is not its own address.
- When a list names one page twice in a language (`/ja/posts/a` and `/ja/posts/a/`), the page gets none of these links in any language: nothing says which URL is the page.
- A page whose `<head>` already has a `<link rel="alternate" hreflang="…">` is left as it is: the site writes its own list, and Hermet adds nothing to it.
- `sitemap.xml` lists each URL once, without the languages: the links in the pages already say them.

**`hreflang`, for a page rendered on request.** Hermet does not know which languages such a page is available in, so its `load` says them, from the site's own data. The page then gets the same links, with the same rules as a generated page:

```rust
pub async fn load(ctx: context::Page<Lang>) -> Result<Option<Article>> {
    let id = ctx.params().require("id")?;
    let languages: Vec<Lang> = languages_of(ctx.shared(), id).await?;  // the site's own query: [Lang::En, Lang::Ja]
    ctx.set_available_languages(&languages);
    // …
}
```

- `set_available_languages` is on `context::Page<Lang>` and `context::BundledPage<Lang>`. It says the languages of this page, not of the site. A page whose `load` does not call it has no `hreflang`.
- The list has the page's own language too, in any order: the links are in the order of the enum. When it is called more than once in a `load`, the last call wins. A `load` that returns `None` (a 404) writes no link.
- What each list gives:

  | The list | The links | In the log |
  |---|---|---|
  | Two languages or more, the default one among them | Each language, and `x-default` | |
  | Two languages or more, without the default one | Each language, no `x-default` | |
  | The page's own language alone | None | |
  | Empty; a language twice; without the page's own language; with a language the page is not in (`.only_in(…)`) | None | A warning that says why |
  | Two languages or more, on a page whose path without its language starts with a language's prefix (`/ja/ja` of the route `/{slug}`): `/ja` is the Japanese top page, and `Lang::path` refuses it | None | A warning that says why |

  The page itself is served in every case.
- **The URLs differ only in the language's prefix**: `/articles/apple` and `/ja/articles/apple`. For a page whose path is another one in another language (`/articles/apple` and `/ja/articles/ringo`), a list of languages does not say which pages belong together. Do not call `set_available_languages` there, and write the `<link rel="alternate" hreflang="…">` tags in the template, with absolute URLs.
- **The links are in the cached HTML of every language of the page.** Hermet does not purge them by itself: when a translation is added or removed, the site purges them all with `Lang::purges` ([Languages of a site](#languages-of-a-site)). Without that purge, a cached copy keeps its old links until its TTL ends.
- A page generated at build time names the languages it was generated in, whatever its `load` gives here.
- Checked on `hermet dev` in the test site `examples/languages-checks`: a page in English alone has no link, a Japanese text added and purged gives both pages the links to each other, and once it is removed and purged the English page has none again.

**`<lastmod>`, from the date the site gives.** A search engine uses `<lastmod>` to choose what to crawl again, and only where it has been right. The only date Hermet knows is the build's, the same for every page at every deploy, so it writes none of its own. A site that knows when a page's content last changed (a post's updated date, the date in a document's front matter) gives it with the URL:

```rust
// src/manifest.rs
.page(Page::at("/posts/{slug}", pages::post::load).prerender_each_dated(pages::post::urls))  // urls: fn() -> Vec<PrerenderUrl>

// src/pages/post.rs
pub fn urls() -> Vec<PrerenderUrl> {
    POSTS.iter().map(|post| PrerenderUrl::new(format!("/posts/{}", post.slug)).modified(post.updated)).collect()
}
```

```xml
<url><loc>https://example.com/posts/hello</loc><lastmod>2026-12-01</lastmod></url>
```

- `.prerender_each_dated(paths)` is `.prerender_each(paths)` with a list of `PrerenderUrl`s. `PrerenderUrl::new(path)` is a URL without a date, and `.modified(date)` gives it one. A URL without a date has no `<lastmod>`, as every URL of `.prerender()` and `.prerender_each(paths)`.
- The date is a date (`2026-12-01`), or a date and time with its seconds and its time zone (`2026-12-01T09:30:00+09:00`, `2026-12-01T00:30:00Z`): what the sitemap protocol (W3C Datetime) and the sitemap schema (`xsd:date` or `xsd:dateTime`) both take. Anything else stops the build with the URL and the value (also `2026-02-30`, a time without its seconds or its zone, and an offset over 14:00). It is checked for every URL, also one the sitemap leaves out.
- Give the date the content changed, not the day of the build and not a file's modification time (a fresh checkout sets it to now). A date that moves at every deploy teaches a search engine to ignore the site's dates.
- For a page at a path without a `{param}`, list its one URL: `.prerender_each_dated(|| vec![PrerenderUrl::new("/about").modified("2026-12-01")])`.
- The list is read only by the render program. The Worker does not carry it or the dates, as with `.prerender_each(paths)`.
- A render package of its own gives the dates to `hermet::write_sitemap_dated`, which is `hermet::write_sitemap` with `PrerenderUrl`s in place of paths: `hermet::write_sitemap_dated(out, generated, &[PrerenderUrl::new("/guide/a/").modified("2026-12-01")])`.
- This is the sitemap static generation writes. A sitemap the site writes itself (`Api::get(shared("/sitemap.xml"), …)`) has whatever the handler writes.
- `examples/prerender-worker` gives a date for `/built` (`src/pages/built.rs`), and `tests/prerender.mjs` checks that `sitemap.xml` has it and no other.

What the site can say per page, with `Page::canonical`:

```rust
.page(Page::at("/copy", pages::copy).until_deploy().canonical(|_| Url::local("/original")))          // another page of this site
.page(Page::at("/posts/{slug}", pages::post).cache(Cache::Ttl(600)).canonical(pages::first_published)) // fn(&RouteParams) -> Option<Url>: Url::https("https://first.example/…")
.page(Page::at("/thanks", pages::thanks).until_deploy().canonical(|_| None))                          // no canonical URL
```

- A page with `only_for` or `cloudflare_access` gets no canonical URL (a page that is not for everyone is not a page for search), unless it names one. The error pages and the page a form shows again (422) get none.
- A page whose canonical URL is not its own address (another URL, or none) is left out of `sitemap.xml`.
- A response on another host than the public origin (the `workers.dev` address, a second domain) carries the same canonical URL. It is not redirected: `hermet dev` and a preview address keep working.
- With a public origin, a template must not write `<link rel="canonical">` itself: the page would name two. Rendering such a page fails (static generation stops; the Worker answers 500 and logs the reason, without caching). Name another URL with `Page::canonical` instead.
- The origin is `https://` and a host name in lower case, with nothing after it. When the Worker lists `domains` or has [routes](#a-path-of-an-existing-host), the origin's host must be one of theirs. It is per mode; a mode for development usually has none, and then nothing is written, as before.
- Not written yet: `og:url` (write it in the template), and a sitemap for pages the Worker renders (a route with `{param}` has URLs only the site's data knows: write it with `Api::get(shared("/sitemap.xml"), …)`, as `examples/law` does. On a site that also has static generation and a public origin, say so with `App::own_sitemap()`: static generation then writes none, and the canonical URLs stay. Without that call, a route written at `/sitemap.xml` stops static generation, because the generated file would be served in its place; a route with a `{param}` that also accepts that path, such as `/{slug}`, does not: the generated file answers its own URL).
- `robots.txt` is the site's file (`public/robots.txt`, or an `Api::get(bundled(…), …)` route when code builds its text). A line `Sitemap: https://example.com/sitemap.xml` in it tells crawlers where the sitemap is; Hermet does not write that file.
- A `public/sitemap.xml` and a public origin together stop static generation: there would be two sources for one list (unless the manifest says `App::own_sitemap()`). When static generation writes a sitemap index, the same is true of a numbered file (`public/sitemap-1.xml`), of a file of that name the render program wrote, and of a route written at its URL (`/sitemap-1.xml`).
- A render package of its own (`hermet_build::run_static`, as `examples/guide`) reads no configuration when it is built. Static generation passes it the mode's origin (`HERMET_PUBLIC_ORIGIN`): `hermet::write_prerendered` writes the canonical URL of the page it is given, and the program calls `hermet::write_sitemap(out, generated, &paths)` once for the sitemap (`paths` is a list of paths, or of `PrerenderUrl`s to give dates).

### Structured data (JSON-LD)

Search engines read structured data (schema.org) to show a page as a rich result: a product with its price, an article with its date, a list of breadcrumbs. It is written as JSON-LD, in a `<script type="application/ld+json">` element. A template does not take a `<script>` of its own, so the element is made in Rust, from the page's data, and placed in the template as a value:

```rust
// src/pages/product.rs
pub struct ProductView {
    name: String,
    price: String,
    structured_data: Markup,
}
hermet::template!(ProductView, "pages/product.html");

pub async fn load(ctx: context::Page) -> Result<Option<ProductView>> {
    let Some(p) = catalog::find(ctx.params().require("id")?) else { return Ok(None) };
    // The fields to publish are named here
    let structured_data = Markup::json_ld(&serde_json::json!({
        "@context": "https://schema.org",
        "@type": "Product",
        "name": p.name,
        "offers": { "@type": "Offer", "price": p.price, "priceCurrency": "JPY" },
    }))?;
    Ok(Some(ProductView { name: p.name, price: catalog::yen(p.price), structured_data }))
}
```

```html
<!-- src/pages/product.html -->
<h1>{name}</h1>
<p>{price}</p>
{structured_data}
```

- **`Markup::json_ld(&value)` takes anything that serializes** (`serde::Serialize`): a `serde_json::json!` value, or a type of the site with `#[derive(Serialize)]`. The site adds `serde_json` (or `serde`) to its own `Cargo.toml`. Hermet has no types for schema.org, and does not check the value against it.
- **A value cannot end the element.** `<`, `>` and `&` are written as `\u003c`, `\u003e` and `\u0026` inside the JSON (and U+2028 and U+2029 as `\u2028` and `\u2029`), so a name that contains `</script>` or `<!--` stays inside the block, and a reader that parses the JSON gets the name back as it was.
- **The Content-Security-Policy does not change.** A browser does not run a data block, so nothing is added to `script-src`.
- **Where it goes is the template's choice**: in the body, as above, or in `<head>` (in a layout, or in a page that is a whole document). A page can have more than one block: each `Markup::json_ld` is one. Google reads both places and several blocks.
- **It works the same in every kind of page**: a page the Worker renders, a page generated at build time, a page whose `load` is marked `#[hermet::build_time]`. The block is a value in the view, rendered with the rest of the template.
- **What is serialized is in the page's HTML, for everyone who gets the page**, also what the page does not show on screen. Name the fields to publish, as in the example; do not pass a row of a database or a user's record as it is. A field added to that type later would be published without anyone deciding it.
- **Put it in the page's shared HTML** (the page's view, its layout, a component), made from the same data as the content it describes. The shared HTML is the same for everyone and is cached, and a `load` receives no session, so a block there holds what the page's shared data holds. A Server Island can place one too, and Hermet does not stop it, but it is not the place for it: the Island's content is added to the page by script after the HTML was read, so a search engine may not see it, and what an Island knows belongs to one visitor.
- `examples/prerender-worker` has three: in the `<head>` of a generated page (`src/pages/about.rs`), after the content of a page whose `load` exists only at build time (`src/pages/built.rs`), and two blocks in a page the Worker renders (`src/pages/on_request.rs`). `tests/json-ld.mjs` opens them in Chromium.

### Cloudflare Web Analytics

On a domain that Cloudflare proxies, Cloudflare Web Analytics can add its script to every HTML page on the way to the browser. A Hermet page's Content Security Policy allows only the site's own scripts, each by its hash, so the browser refuses that script: nothing is measured, and every page logs an error in the console ("Loading the script 'https://static.cloudflareinsights.com/beacon.min.js/…' violates the following Content Security Policy directive"). The `workers.dev` address does not show it, because Cloudflare adds the script only on a domain of yours.

To let it run, say so in the mode's configuration:

```rust
// cloudflare.rs
Config::new().web_analytics().worker(Worker::new("my-site").compatibility_date("2026-11-13"))
```

- The policy of every page then names the one host the script is served from: `script-src … https://static.cloudflareinsights.com`. Cloudflare adds the script after the page is written, so there is no hash to name it by.
- Nothing else changes. The script reports to `/cdn-cgi/rum` on the page's own host, which `connect-src 'self'` already allows, and it runs under `require-trusted-types-for 'script'` as the site's own scripts do (checked in Chromium on 2026-11-30, with the script Cloudflare adds on `hermet.build`).
- It is off unless written, and it is per mode: a site that does not ask for it loads no script from another host. There is no setting for other hosts.
- It does not turn Web Analytics on or off. That is a setting of the domain at Cloudflare. To keep the script off a site that does not want it, turn it off there (a Configuration Rule with "Disable Real User Monitoring (RUM)" takes precedence over the other settings).
- A static generation package rendered apart from the Worker (`hermet_build::run_static`, as `examples/guide`) has no mode to read, and its pages keep the policy without the host.

### Offline pages (a Service Worker)

A site with static generation can let its generated pages open offline. Say so in the mode's configuration:

```rust
// cloudflare.rs
Config::new().build(Build::prerender()).service_worker(ServiceWorker::scope("/")).worker(Worker::new("my-site").compatibility_date("2026-11-13"))
```

After a visitor's first visit, every generated page under the scope opens offline as it does online, a page the visitor has not opened included: its text, styles, fonts, images and Client Islands. Only what talks to the server (a form, an API call) does not work offline.

With the declaration, Hermet writes `/sw.js` itself, during static generation; the site does not write one, and a `/sw.js` of the site's own stops the build. A Service Worker can answer any request in its scope with a response it makes, headers included: one of the site's own would be the one place where site code could change a page's Content Security Policy, or keep on the device a page sent with `private, no-store`.

A site without the declaration can place a `/sw.js` of its own (its render program or `assemble` writes it, as in `examples/guide`). What that Service Worker answers is outside Hermet's checks: the policy Hermet gives a page is not kept for a response the Service Worker makes in its place.

**Who can read the stored pages?** Both Hermet's Service Worker and the one in `examples/guide` save pages the visitor has never opened. If the network request fails, anyone using that browser profile can read the saved pages, even after the visitor signs out or loses access. Only make pages available offline if they may still be read then.

If you use the guide sample behind Cloudflare Access, a sign-in redirect can prevent the browser from updating `/sw.js` or saving the pages needed to install the update. An older Service Worker can keep showing saved pages even online, so you may never see the sign-in screen.

- **If your session expired**, open a protected URL on the same site that the guide does not save for offline use. Sign in there, then revisit the guide so the browser can update the Service Worker.
- **If you no longer have access** or cannot reach the sign-in screen, clear this site's data in the affected browser profile. This removes the Service Worker and its saved pages, along with other local data for that site.

**What is stored** is decided at build time, from the finished pages (after the render program and `assemble`, before the checks):

- the generated pages under the scope;
- the same-site files they name: the site's CSS file(s) (`css = "external"` or `"split"`), the font CSS file (`font_css = "external"` or `"deferred"`) and the fonts of `@font-face`, images (`<img src>`, `srcset`, `<video poster>`), Client Island JS, the modules and the JS loaded later that the import map names, icons, and the web app manifest with its icons.
- Not stored: a page the Worker renders on request, a page outside the scope, audio and video, and a file a page only links to (`<a href="/report.pdf">`).

Page checks and the Service Worker look up assets only among regular files in the generated output and `.hermet/public`. The root files `_headers` and `_redirects` configure deployment and cannot be used as assets. Separate folders with `/` in URLs. For example, use `/images/logo.png` to reference `logo.png` in the `images` folder. Hermet does not treat `%2F` or `%5C` as folder separators. Relative paths such as `../images/logo.png` work as usual.

`hermet build` says what it wrote: `Service Worker: /sw.js (scope /, version 2a4fb80b52ab28dc) stores 3 generated pages and 6 files they need: 21503 bytes (21.5 kB) before compression, downloaded at a first visit`. The size is the total of those pages and files as they are written; they are sent compressed, so a visitor downloads less (Cloudflare chooses the compression, so the build does not guess that number).

**How a request is answered** once the Service Worker is installed:

| Request | Answer |
|---|---|
| A file whose URL carries a hash of its contents (a file of `assets/`, Client Island JS and modules, the site's CSS file, the font CSS file) | From the stored copy; from the network when there is none (a new page names new files) |
| A stored page, or a stored file at a fixed URL (a file of `public/`, a file the render program placed) | From the network; from the stored copy only when the network cannot be reached |
| Everything else | The network, untouched |

So online, everything except files that cannot change comes from the server as it is now, and offline everything comes from one version. Nothing is stored after installation: a response fetched later is never kept.

**Versions.** Each build has a version, made from the scope, the stored pages and files (their contents) and the headers they are served with.

- A deploy that changes one image under an unchanged URL, or only the pages' policy, is a new version.
- A version is installed only when every file is of that version: each page by its own `hermet-sw-version` header that static generation writes into its `_headers` rule (made from that page's URL, HTML and matching `_headers` rules; a page's contents are not compared, because Cloudflare can change HTML on its way out, as Web Analytics does), every other file by the SHA-256 of its contents. If one is not, or cannot be fetched, the version is not installed and the one before keeps answering.
- On a site with more `_headers` rules than Cloudflare takes (100), the stored pages can carry one `hermet-sw-version` between them in place of one each, so that their rules can be collapsed ([Rendering and serving HTML](#rendering-and-serving-html), `_headers` is limited to 100 rules); the build says when it does. That one version is made from every stored page's own, so it changes when the HTML or the matching rules of one page change, and not when only another file does. Installation then copies every stored page from the earlier cache while no page changed, and fetches every stored page again when one did. A build that goes from one version each to one between them, or back, is a new version, and every stored page is fetched once.
- When an earlier complete cache of the same scope is already in Cache Storage, installation copies unchanged entries from it instead of fetching them again: a page when the stored copy carries that page's `hermet-sw-version`, and any other file when the non-page `_headers` rules have not changed and the stored copy matches the SHA-256 the build recorded. Only new or changed entries are fetched (when the non-page headers changed, every non-page file is fetched again). Because a reused page is taken on the `hermet-sw-version` header of the stored copy alone, a change on Cloudflare's side to what is added to HTML on its way out does not reach the stored copy of a page until that page itself changes.
- What installation fetches is downloaded in full (`cache: "reload"`), even when the browser's HTTP cache has a copy, so that it is stored with the headers the server sends now. The browser's copy can be of an earlier deploy: a hashed file that a deploy removed and a later one restores has the same URL and bytes, and the browser keeps it for a year (`immutable`). Revalidating that copy would not do: a 304 only adds the headers it carries to the copy, so a header the server no longer sends stays, and Chromium keeps some headers, such as `X-Content-Type-Options` and `X-Frame-Options`, as they were. A file the page has just loaded is therefore downloaded again when the version that stores it is installed: at the first visit, the page and the files it loaded; at an update, a changed page and the new hashed files it loaded (`crates/hermet-build/tests/sw_headers_browser.mjs`, run by CI in Chromium, goes through four deploys and checks the headers of every stored entry).
- A cache written by the Service Worker of an earlier Hermet, which took files from the browser's HTTP cache and revalidated others, can hold entries with the headers of an earlier deploy. Nothing is reused from it: the complete marker of a cache carries its format (`hermet-sw-format`), and a cache without the current one is left out of reuse. So the first installation after a site moves to a Hermet with this change downloads every stored page and file once, as a first visit does, and the deploys after it reuse unchanged entries again. If that installation fails, the earlier cache stays as it was and keeps answering offline.
- A deploy that goes back to a version the browser still has whole (the one in use, while a newer one waits) uses that version's cache as it is: nothing is fetched or written again, so nothing can go wrong with the cache in use.
- A new version does not take over at once. It waits until the pages opened under the version before are closed (what a browser does when a Service Worker does not ask otherwise). A tab left open across a deploy can therefore still load its Client Island JS later; without a Service Worker that file is gone after the deploy ([Deployment settings](#deployment-settings)).
- `/sw.js` is served with `Cache-Control: no-cache`, so the browser sees a new version at its next check.

**Registration and the policy.** Every page registers the Service Worker when it has loaded, generated or rendered on request, in the scope or not; being registered does not mean a page is stored. The policy of every page gets what registering needs: the hash of the registration script in `script-src` (a policy with `default-src` and no `script-src` gets a `script-src` with the words of `default-src` and the hash), `worker-src 'self'` (a `worker-src` the policy has already gets `'self'`, in place of `'none'`), and `trusted-types hermet-sw` in place of `trusted-types 'none'` (one Trusted Types policy, which passes `/sw.js` and nothing else; Hermet's script creates it while the page's head is read, before a Client Island or a module of the site runs, so they cannot take the name). A render package of its own (`hermet_build::run_static`) needs nothing: static generation adds the script and the policy to the pages it wrote. The script goes at the end of the page's `<head>`, read as a document: a `</head>` in a comment does not end the head, and the script's text in a comment, an attribute value or a `<template>` is not taken for the script. In a page whose HTML the site writes itself (a render package of its own, `assemble`), a script written earlier in the head that is not a module and has no `defer` runs before Hermet's.

**The scope** is `"/"` or a folder that starts and ends with `/` (`"/guide/"`). The browser keeps the Service Worker away from every URL outside it. The first installation fetches every stored page and file (later deploys fetch only what changed), so the scope also decides how much a visitor downloads on the first visit: the build's line gives the size. On a site with many generated pages, [`css = "external"`](#styles-css) keeps the site's CSS out of every stored page. A scope with no generated page under it (a misspelled one, most likely) stops the build.

**Changing or removing it.**

- Another scope: the registration of the scope from before removes itself and its caches once its pages are closed. Nothing else is needed.
- A site that stops using a Service Worker writes `ServiceWorker::removed()` and keeps it for as long as visitors may come back with the earlier one. `/sw.js` is then a Service Worker that unregisters itself and deletes the caches Hermet's Service Worker made; the pages no longer register one. Deleting the `service_worker(…)` call instead leaves the earlier Service Worker in the visitors' browsers.
- Only caches whose name starts with `hermet-sw ` are deleted. Caches of the site's own, or of a Service Worker the site had before Hermet's, are left alone.

Limits and what was checked:

- The build must be static generation (`Build::prerender()`); only generated pages are stored. A route at `/sw.js`, or a `sw.js` placed by the render program, `assemble` or `public/`, stops the build.
- Offline, a stored page opens at its own URL, with or without a query string (`/docs/a/?utm_source=x`). The URL that redirects to it online (`/docs/a`) does not open offline.
- It is per mode. `hermet dev` serves it as production does (`http://127.0.0.1` is enough for a Service Worker).
- Not there: push notifications, writing while offline, and removing the caches of an earlier Service Worker of the site's own.
- Checked on `hermet dev` in Chromium, Firefox and WebKit (`examples/offline`, `tests/offline.mjs`: twelve deploys, with the network cut and with answers from another deploy; Firefox and WebKit by `.github/workflows/offline-browsers.yml`), on Cloudflare with a workers.dev address in Chromium, and by hand in Safari on a Mac and an iPhone (the first installation and pages opened offline). Not checked yet: a proxied domain with Web Analytics on. A Cloudflare feature that rewrites a file other than HTML on its way out would keep a version from being installed.
- That a Client Island or a module of the site cannot create the policy `hermet-sw` before Hermet does is checked in Chromium (`crates/hermet-build/tests/sw_policy_browser.mjs`, run by CI): a module that tries is refused, with and without `navigator.serviceWorker`, and the Service Worker is still registered and becomes active. This holds from 0.8.0.
- In Safari on a Mac, the first page opened after the network is turned off can take a few seconds (about 5 when it was measured), once: a page is asked from the network first, and Safari takes that long to report the failure. Chrome on the same Mac and Safari on an iPhone open it at once.

### Deployment settings

Run `hermet deploy` (above) in the site's folder (where `cloudflare.rs` is). Where you run it from (CI or by hand) is up to you.

A browser that received HTML just before a deploy may request the JS right after it; the new version does not have that JS, so the request can return 404. Only that page's Client Islands stop working (forms still work), and reloading the page fixes it. A site with a [Service Worker](#offline-pages-a-service-worker) does not have this for its generated pages: the tab keeps the files of the version it was opened under. Otherwise Hermet has no mechanism to prevent it. Whether the previous version's JS remains available for a while after the next deploy has not been verified yet.

Hermet writes the settings it needs into every mode's configuration: the cache disabled for the Gate and enabled for the Shared Renderer and shared by the Worker's versions (`cross_version_cache`), the binding the Worker reads its version from (`HERMET_WORKER_VERSION`; see [the cache and deploys](#keeping-a-page-across-deploys)), `main`, and (with public files) `.hermet/public`. A mode's function returns the rest of its configuration (Worker name, compatibility date, storage, vars, cron); nothing is inherited between modes, so what modes share is ordinary Rust (a function that more than one mode calls).

## Repository layout

| Path | Contents |
|---|---|
| `crates/hermet` | The Gate and Shared Renderer entrypoints, middleware, pages and caching, members-only pages, forms and APIs, Origin checks, purge, escaping, and `Url` |
| `crates/hermet-macros` | `hermet::template!` (reads the HTML file and checks it against the view type) |
| `crates/hermet-syntax` | Template parsing, SHA-256 for CSP hashes, checks for finished HTML and `_headers` |
| `crates/hermet-build` | Called from the site's `build.rs`: CSP hashes, extraction of Client Island JS, checks of the configuration of the mode being built, and the file for `wrangler dev` (`.hermet/wrangler/<mode>.json`). Also static generation and the public-directory check `hermet-check-public` |
| `crates/hermet-cli` | The `hermet` CLI: project scaffolding (`new`), checks without compiling (`check`), the build (`build`), running a site locally on workerd (`dev`), deploying to Cloudflare (`deploy`), setting secrets (`secret put`), changing the session key (`session-key`), and D1 migrations (`d1 migrate`). The checks call the same diagnostics as `hermet-build` |
| `examples/shop` | Sample shop (product list, product pages, cart, members-only pages, offers by member type, login) |
| `examples/law` | Sample site for reading statutes (static files, audio, webhooks, and more) |
| `examples/guide` | Static generation sample (render program in a package of its own) |
| `examples/prerender-worker` | Static generation sample (render program in the site's own package, with a Client Island) |
| `examples/markdown` | Test site for pages from folders of Markdown (`App::markdown`: the standard page, `layout.html`, `style.css`, and a page function of the site's own; `tests/markdown.mjs`; never deployed) |
| `examples/min-form` | The smallest form site (one page, one form, a thank-you page; nothing stored) |
| `examples/contact` | A contact form that notifies the owner by email, with the number of emails held by an exact limit in D1 (`Limit::exact`) and a Rate Limiting brake at the form's entrance |
| `examples/queue` | Background jobs with Cloudflare Queues: a form that queues jobs, a consumer that retries, and a second consumer on the dead letter queue |
| `examples/inbox` | A site that receives email (`App::incoming_email`): each message goes to R2 as it arrives, and a queue hands it to a consumer |
| `examples/summaries` | A model of Workers AI that summarizes posts: a form that answers at once, a queue's consumer that calls the model, and the answers for `hermet dev` in `dev/ai.json` |
| `examples/programs` | APIs for programs outside the browser (`ProgramApi`): a JSON API with a key per customer, a route with one token, and a small MCP server |
| `examples/upload` | A photo wall: an HTML form with a file (`Form::upload`), stored in R2 as it arrives and shown again by the site |
| `examples/images` | Images at several widths, made by Cloudflare Images (`App::images`): photos that visitors send, from R2, and a picture of the site, from `assets/` |
| `examples/counter` | A Durable Object that counts: a form's handler calls the class, and a Server Island shows the number |
| `examples/rooms` | Rooms on a WebSocket route: the visitors of a room see each other's words, a form's handler sends to a room, and a Client Island opens the connection |
| `examples/languages` | A site in two languages: pages generated at build time in the languages each was written in, the redirect of a path without a language, a Server Island in the page's language |
| `examples/login` | Logging in with a one-time code sent by email, with no password stored (`EmailLogin`), and a page for members only |
| `examples/status` | Demo on Cloudflare's public status data: static generation and pages rendered on request in one site, a weekly job writing the shared-data D1 and KV |
| `examples/shared-kv-checks` | Test site for the shared-data KV's read and write boundary (`tests/shared-kv.mjs`; never deployed) |
| `examples/keep-checks` | Test site for pages kept across deploys (`tests/local.mjs`; `tests/deploys.mjs` deploys it to check them on Cloudflare) |
| `examples/client-loading` | Test site for how a Client Island's JS reaches the browser (`tests/loading.mjs`; never deployed) |
| `examples/offline` | Test site for the site's Service Worker (`tests/offline.mjs`; deployed only to check it on Cloudflare) |
| `examples/search` | Test site for a render package of its own with JavaScript: a Client Island and a module made at build time (`tests/search.mjs`; never deployed) |
| `examples/access-checks` | Test site for pages, forms and APIs behind Cloudflare Access: the tokens and keys, and a cached page that several people share (`tests/verify.mjs`) and `hermet dev --access-email` (`tests/dev.mjs`); never deployed |
| `examples/languages-checks` | Test site for the cache and the purges of a page in languages, and for a form in the language of its page (`tests/local.mjs`; never deployed) |
| `examples/websocket-checks` | Test site for the WebSocket routes on `hermet dev` (`tests/rooms.mjs`; members, the end of a session and the closing of its connections in `tests/members.mjs`; the revocation of a user where the Worker has the record of revocations, with the routes and without them, and where it has none in `tests/record.mjs`; the logout form's pages in a browser in `tests/logout.mjs`; what a handshake, a close and a logout ask of a user's record and what it writes, with the rooms a session left, in `tests/cost.mjs`) and for what each state of a mode's routes (`Worker::websockets`) puts into the built Worker and has the build say of the routes in the code (`tests/modes.mjs`; never deployed) |
| `website/` | The Hermet website, built with the crates of this repository and published with each release: the landing page, the getting-started guide, the FAQ, the security page and the Beginner's Book, generated at build time, with their Client Islands ([website/README.md](website/README.md)). `.github/workflows/website.yml` builds it with the `hermet` CLI and publishes it with `hermet deploy` to [hermet.build](https://hermet.build) |
| `docs/verification.md` | Verification records and edge-case rules |
| `.github/workflows/release.yml` | Makes a release and its tag `vX.Y.Z` on `main` when run by hand, and publishes the crates and the website. The version is read from `crates/hermet-cli/Cargo.toml`; one that is typed must be the same (the steps, and where the version is written, are at the top of the file) |
| `.github/workflows/release-checks.yml` | On a pull request that changes the version: the checks the Release workflow runs before the tag (every place names the version, the Cloudflare versions it was tested against are recorded, the tag does not exist yet, the lock files match, the crates can be packaged), from the same script, `.github/scripts/release-checks.sh`. Nothing is released |
| `.github/workflows/cloudflare-baseline.yml` | Run by hand on the branch of a release: takes the latest Wrangler, its workerd and `@cloudflare/config`, records Wrangler's answers for the comparison tests, and gives the changes as a patch ([the steps](.github/scripts/cloudflare-baseline.md)). The versions of a release are in `.github/cloudflare-baseline.json` |
| `.github/workflows/audit.yml` | Once a week, `cargo audit` compares the crates in the lock files with the RustSec list of known vulnerabilities. A known vulnerability fails the run; warnings do not |
| `.github/workflows/crates.yml` | Once a week, `cargo update` in the three lock files, proposed in one pull request. It changes no `Cargo.toml`; the pull request lists the newer versions that those do not allow, and `crates-results.yml` keeps the results of its checks there |
| `docs/ci-examples/` | The workflows the samples are deployed with (`hermet deploy --no-build` across two jobs), as examples to copy: they are not run from this repository |
| `scripts/` | Dependency allowlist check (`check-deps.mjs`), running a command against a site served by `hermet dev` (`with-hermet-dev.sh`), and other scripts |

The only external dependencies that Hermet brings into a site's Wasm are workers-rs and the crates workers-rs already uses (serde, wasm-bindgen, url, and so on); what a site adds in its own `Cargo.toml` is the site's to choose. `hermet-build`, which runs only at build time, uses `toml` and `url` (plus `oxc` only when the experimental JS bundling feature is enabled). `hermet-cli`, which runs on your machine, uses `reqwest`, `aws-lc-rs` (streaming SHA-256 for cached workerd executables), `blake3`, `getrandom` (the random bytes of a new session key), and `cap-std` and `cap-fs-ext` (the folders and files made by `hermet new`). All of them are managed by the allowlist in `scripts/check-deps.mjs`, which this repository's CI runs.

Design handler APIs so that Rust can infer closure parameter types wherever possible. Preserve compile-time restrictions on what each handler can access. Test both inference and rejected operations: `crates/hermet/tests/context_types.rs` has the handlers and closures as a site writes them, and `scripts/check-get-deps.mjs` and the `compile_fail` examples of `crates/hermet/src/context.rs` have what must not compile.

## License

MIT. See [LICENSE](LICENSE). What Hermet follows or uses from other projects (the stand-ins of `hermet dev` follow Wrangler and Miniflare; the table of file types comes from mime; the direction of a language comes from Unicode CLDR, under the Unicode License v3 in [crates/hermet-macros/LICENSE-UNICODE](crates/hermet-macros/LICENSE-UNICODE)) is in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
