# Locales spike

EXPERIMENT for #302, #316 and #317. It is here to try the public API in a real site, and is not a sample: it is not
deployed, not in CI, and not meant to be merged.

- `src/lang.rs`: the languages of the site, as an enum with `#[derive(hermet::Locale)]`.
- `src/manifest.rs`: `App::new(…).locales::<Lang>()`, and pages whose `load` takes a context with the language
  (`context::Page<Lang>`, `context::BundledPage<Lang>`, `context::MemberPage<Lang>`), beside a `load` of today.
- `src/pages/home.rs`: links made from the type (`lang.url(&Lang::path("/about")?)`, `ctx.url_in(…)`), and two Server
  Islands that take the language (`context::ServerIsland<Lang>`, `context::ServerIsland<context::WithQuery<Lang>>`).
- `src/cases.rs`: what must not compile, each case behind a feature. `sh examples/locales-spike/cases/run.sh` (from the
  repository's root) records what the compiler says, with `cargo check` and with `cargo build`, in `cases/`.
- `option-a/`: four ways to compare a Server Island's language type with types alone, and why each does not compile.
- `editor/completions.py`: asks rust-analyzer what it offers after `ctx.`, `Lang::` and so on; `editor/completions.md`
  is its answer.

The routing is the smallest that lets the types be tried: a page with a language type is copied once per language when
it is added to the manifest. `hermet build` here writes `about.html`, `ja/about.html`, `pt-br/about.html` and
`ar/about.html`.

## Second round: three points

1. A page whose `load` takes no language is one page per language, and may carry a Server Island that takes the
   language. The page's language type is no longer read from its `load`: it is left open and the manifest decides it
   (`App<Lang>::page` accepts `Page<Lang>`). A Server Island is compared with that type, at the same moment as before
   (`cargo build`, not `cargo check`). `/terms`, `/plain`, `/notice` and `/framed` of this site are such pages.
   `.unlocalized()` keeps a page out of the languages (`/status`): it exists only on a page whose `load` takes no
   language, and the page's Islands take none.
2. `App<Site>` is `AppCore` (the contents) and the type. Every method is written once, for every `Site`.
3. `.locales()` takes its type from the function's return type (`pub fn app() -> App<Lang>`). `.locales::<Lang>()` is
   still accepted.

What it costs:

- A page whose `load` takes no language, built and never given to a manifest, has no language type: the compiler asks
  for one (`cases/page-without-a-manifest`). Six tests of the `hermet` crate name the type now (`let page: Page = …`).
- A page held in a variable or a field whose type is written `Page` is a page of a site without languages. A site with
  languages writes `Page<Lang>` there (`cases/page-typed-without-language`; the message is the one of `.locales()` and
  wants a better one).
- A layout given through a `PageBody` (`PageBody::bundled(load).layout(f)`) wires its Islands before the page meets
  the manifest, so an Island there cannot take the language (`cases/island-lang-in-pagebody-layout`). `Page::at(…,
  load).layout(f)` can.
- The two pages of the email login are added at their paths as written, on every site.
- `hermet check --full` runs `cargo check`, so it does not see a Server Island of the wrong language type
  (`cases/confirm/hermet-check-full.txt`). `hermet build` does, in the release build of the Worker
  (`cases/confirm/hermet-build.txt`).
- `crates/hermet-cli/tests/check_rust.rs` has one test that reads the compiler's words for a Server Island of the
  wrong shape. The words changed with the first round, and the test still expects the old ones.

## What `hermet check --full` would run

Times of this site in one container (seconds; "first" builds every dependency, "after an edit" is the mean of three):

| | first | after an edit | stops a Server Island of the wrong language type |
|---|---|---|---|
| `cargo check --target wasm32-unknown-unknown` (today) | 21.6 | 0.2 | no (6 cases of 6 compile) |
| `cargo build --lib` (native) | 23.6 | 0.8 | yes (6 of 6) |
| `cargo build --lib --target wasm32-unknown-unknown` | 27.1 | 0.8 | yes (6 of 6) |

The `shop` sample (1,410 lines of Rust), after an edit: 0.25, 0.6, 0.75. A build shares nothing with a check: its first
run builds the dependencies again. One build names each pair of an Island function and a language type once: two
templates with the same wrong function are one error, and the second shows after the first is fixed.

## A page outside the manifest's chain

On a site without languages these compile as before: a helper that returns `Page`, a page in a variable then given to
the manifest, pages in a `Vec` added in a loop, a page in a field of type `Page`, a helper that takes and returns
`App`, a page changed step by step in a `mut` variable, a closure that makes pages, the manifest in a variable. What
does not: a page whose `load` takes no language, made and given to nothing whose type is written.
