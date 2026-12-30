# Working on the Hermet repository

These notes are for coding agents that change this repository. The notes for
building a site with Hermet are a different file,
`crates/hermet-cli/templates/AGENTS.md`, which `hermet new` copies into a site.

## What Hermet cares about

This is a summary. Before you design a feature or change a public API, read the
guide's philosophy chapter
(`website/src/components/guide/chapters/philosophy.html`), and "How it works" and
"Design philosophy" in the README.

- **Code that is easy to follow**, whether a person or an AI agent wrote it. The
  caching choice stays next to the route, even when a default would save a few
  words.
- **Shared pages and personal content stay apart.** The code that renders a
  shared page never receives the visitor's session. A Server Island renders what
  is personal.
- **Mistakes are found early**, at build time where we can.
- **Built on the web.** HTML forms, links and redirects come first, and the
  server keeps the one copy of the data. A Client Island adds a little
  JavaScript for interactions.
- **Small sites stay small.** A feature is also judged by what it adds to a site
  that leaves it off, from extra setup to the size of the Worker.

These have no fixed order. When they pull in different directions, it depends on
the case: explain the conflict and the options to the maintainer, who decides.

When you propose or review a change, ask:

- Would the code make sense to someone new to Hermet?
- Does each part have access only to what it needs?
- Could a mistake be caught earlier?
- What does this cost a site that doesn't use it?
- Is the added complexity worth the benefit?

## Wait for the maintainer

- Changes reach `main` through a pull request. Do not merge a pull request,
  whoever opened it, unless the maintainer asked for that merge.
- The maintainer decides version numbers, releases and when the website is
  published. Do not run the Release workflow, or the Website workflow to
  publish, until asked. The release steps are at the top of
  `.github/workflows/release.yml`.

## Keep a pull request to what was asked

- Do not add features or changes that were not asked for. If you think one is
  worth adding, say so before you add it.
- A pull request that adds or fixes a feature also updates the README and the
  website's guide (`website/src/components/guide/chapters/`).
- Do not run `cargo fmt` on existing files. The code is not formatted with
  rustfmt, so it rewrites lines that have nothing to do with your change.

## Tests

- `cargo test --locked` at the root covers `crates/*` except the CLI. For the
  CLI, add `--manifest-path crates/hermet-cli/Cargo.toml`. The website is also
  a workspace of its own, and the examples are not in the default run.

## Vulnerabilities

- Before you post a review or open an issue or a pull request, check whether
  what you found is listed under "What counts" in `SECURITY.md`.
- If it is, tell the maintainer in private. Try a private advisory (the
  repository's Security tab) first, rather than a public pull request.
- If it affects a released version, the fix and its release go out together.
  The maintainer still decides when to run the release. Until it is out, do
  not write how to exploit or reproduce the problem in an issue, a pull
  request, a comment or a commit message.
- If another rule here conflicts with security, security comes first. Explain
  the conflict and the options to the maintainer, who decides.
