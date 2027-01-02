# Working on the Hermet repository

For agents that change this repository. The notes for building a site with
Hermet are in `crates/hermet-cli/templates/AGENTS.md`.

## What Hermet cares about

- **Code that is easy to follow**, whether a person or an AI agent wrote it. The
  caching choice stays next to the route, even when a default would save a few
  words.
- **Shared pages and personal content stay apart.** The code that renders a
  shared page never receives the visitor's session. A Server Island renders what
  is personal.
- **Mistakes are found early**, at build time where we can.
- **Built on the web.** HTML forms, links and redirects come first, and the
  server keeps the one copy of the data.
- **Small sites stay small.** Look at what a feature adds to a site that leaves
  it off, and whether the added complexity is worth the benefit.

These have no fixed order. When they conflict, explain the options to the
maintainer, who decides.

Before you design a feature or change a public API, read "How it works" in the
README and the guide's philosophy chapter
(`website/src/components/guide/chapters/philosophy.html`).

Then compare the work required of site developers with Hermet and with
workers-rs alone for the same task and guarantees. Consider code, files to
edit, repeated declarations, and new concepts to learn. What work could Hermet
take on instead?

## Pull requests

- Changes reach `main` through a pull request. Do not merge one, whoever opened
  it, unless the maintainer asked for that merge.
- Do not add features or changes that were not asked for. If you think one is
  worth adding, say so first.
- A pull request that adds or fixes a feature also updates the README and the
  website's guide (`website/src/components/guide/chapters/`).
- Run `cargo fmt` before you commit Rust code, in each workspace you changed:
  the root, `crates/hermet-cli` and `website`. CI checks the format.
- `cargo test --locked` at the root does not test the CLI
  (`--manifest-path crates/hermet-cli/Cargo.toml`), the website or the examples.
- To verify MSRV compatibility locally (Rust 1.91, with the
  `wasm32-unknown-unknown` target installed), run the same checks as the `msrv`
  job in `.github/workflows/ci.yml`:
  - Root workspace: `cargo +1.91 check --locked`,
    `cargo +1.91 check --locked -p hermet` (and with `--features markdown`,
    `--features locales`, `--features markdown,locales`), and
    `cargo +1.91 check --locked -p hermet --target wasm32-unknown-unknown`
    (`hermet-build --features experimental-island-bundle` requires Rust 1.98+
    via `oxc` and is checked on `stable`).
  - CLI workspace:
    `cargo +1.91 check --locked --manifest-path crates/hermet-cli/Cargo.toml`.

## Releases

The maintainer decides version numbers, releases and when the website is
published. Do not run the Release workflow, or the Website workflow to publish,
until asked. The steps are at the top of `.github/workflows/release.yml`.

## Vulnerabilities

- Before you post a review or open an issue or a pull request, check what you
  found against "What counts" in `SECURITY.md`.
- If it counts, tell the maintainer in private, and try a private advisory (the
  Security tab) before a public pull request.
- If it affects a released version, the fix and its release go out together.
  Until then, do not write how to exploit or reproduce it in an issue, a pull
  request, a comment or a commit message.
- If another rule here conflicts with security, security comes first. Explain
  the options to the maintainer, who decides.
