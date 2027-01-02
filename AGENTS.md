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
- The non-Wrangler `deploy_rust` integration tests need `HERMET_DEPLOY_MOCK_TEST=1`,
  `worker-build`, `wasm32-unknown-unknown`, and `fhl` on `PATH` (for the guide
  clean-checkout test). Run them single-threaded so parallel `worker-build`
  calls do not evict `wasm-bindgen` versions:
  ```sh
  HERMET_DEPLOY_MOCK_TEST=1 cargo test --locked --manifest-path crates/hermet-cli/Cargo.toml \
    --test deploy_rust -- --exact --nocapture --test-threads=1 \
    hermet_dev_checks_a_build_that_a_deploy_may_send \
    static_generation_runs_with_the_chosen_mode_and_goes_to_its_target \
    the_guide_is_built_without_a_token_and_deployed_from_a_clean_checkout \
    the_shop_is_built_without_a_token_and_deployed_from_a_clean_checkout_in_each_mode \
    static_generation_needs_no_node_wrangler_or_token_and_its_output_deploys
  ```
- Local example regression scripts run against `hermet dev` via
  `scripts/with-hermet-dev.sh` (remove temporary `.dev.vars` files afterwards):
  - Shop (from `examples/shop` after `hermet build`):
    ```sh
    sh ../../scripts/with-hermet-dev.sh 8788 /products default sh -c \
      'node tests/head.mjs && node tests/redirect.mjs && node tests/relogin.mjs && node tests/sold-out.mjs && node tests/middleware.mjs'
    printf 'MAINTENANCE=on\n' > .dev.vars
    sh ../../scripts/with-hermet-dev.sh 8788 /maintenance default node tests/middleware.mjs http://127.0.0.1:8788 maintenance
    rm -f .dev.vars
    ```
  - Law webhooks (from `examples/law` after `hermet build` and `hermet build --mode local-checks`):
    ```sh
    printf 'DEMO_WEBHOOK_SECRET=whsec_local_test\n' > .dev.vars
    sh ../../scripts/with-hermet-dev.sh 8789 /login default node tests/webhook.mjs http://127.0.0.1:8789
    hermet build --mode local-checks
    printf 'DEMO_WEBHOOK_SECRET=whsec_local_test\nDEMO_OR_ONLY=whsec_or_only_local\nDEMO_PLAIN_VAR=plain\n' > .dev.vars
    sh ../../scripts/with-hermet-dev.sh 8789 /login local-checks node tests/webhook-or-only.mjs http://127.0.0.1:8789
    rm -f .dev.vars
    ```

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
