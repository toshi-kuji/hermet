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
