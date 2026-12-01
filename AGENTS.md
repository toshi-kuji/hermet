# For agents working on this repository

## Changing the code

Do not push to `main`: it is protected, and a push to it is refused. Make a branch, push it, and open a pull request
against `main`. The owner reviews and merges it. This holds for every change, documentation included.

## Releasing

Do not push a tag. To release, run the Release workflow by hand on `main` with the version:

```text
workflow: .github/workflows/release.yml   ref: main   inputs: { version: "vX.Y.Z", notes: "(optional Markdown)" }
```

The workflow makes the release and its tag on the commit it ran on, with its own token, after checking that every
crate under `crates/` has that version. `notes` goes above the list of merged pull requests GitHub writes: give a
summary of the release there, in a few lines of Markdown.

Before releasing a new version, in one pull request:

- set `version` in every `crates/*/Cargo.toml`, and in `website/Cargo.toml`;
- set the same version where one crate names another (`version = "=X.Y.Z"` beside `path = …` in
  `crates/hermet-build/Cargo.toml` and `crates/hermet-cli/Cargo.toml`): the crates published on crates.io depend on
  each other at exactly the version they were released with;
- update the three `Cargo.lock` files (the root one, `crates/hermet-cli/Cargo.lock` and `website/Cargo.lock`);
- change the version in the install lines (`cargo install hermet-cli --version X.Y.Z --locked`): the README's, `website/README.md`'s, and the one the website shows
  (`website/src/components/start_commands.html`);
- change the version in the guide on the website: the install line and the output of `hermet --version` in
  `website/src/components/guide/chapters/setup.html`, and "(version X.Y.Z)" in `chapters/about.html` and in the footers
  of `website/src/pages/guide/index.html` and `chapter.html`. Read the guide against the release while there: it
  describes what the released Hermet does.

`hermet new` writes a new site's dependency on Hermet at the tag of the CLI's own version, so the tag and the crates'
version must be the same.

The Release workflow also publishes the four crates behind the `hermet` command on crates.io, from the released
commit, after it has made the tag: `hermet-syntax`, `hermet-config`, `hermet-build`, then `hermet-cli` (the job
`crates`, with the secret `CARGO_REGISTRY_TOKEN`). The website is published after them, because its install line names
that version. A published version cannot be removed: running the Release workflow is what publishes, so ask the owner
before running it. If the job stops half way, run it again (Actions → the run → Re-run failed jobs): a crate whose
version is already on crates.io is passed over. Each crate is built from its package against the crates already on
crates.io before it is uploaded, in a step that does not have the token; the upload itself builds nothing. If crates.io refuses the token (expired, revoked, or not allowed to
publish one of the four: the workflow does not test this before the tag), the release stands and the website is not published:
have the owner replace the secret, then re-run the failed jobs. Do not publish by hand unless that fails too. The
steps are in `.github/scripts/publish-crates.sh`; `publish-crates.test.sh` tests them without crates.io, and CI runs it. `hermet` and
`hermet-macros` are not published (the runtime depends on a workers-rs that is not released).

## The website

The website (`website/`) is built with the crates of this repository at the same commit (paths in its `Cargo.toml`).
A change to the framework that the site or its text must follow changes the site in the same pull request; the
Website workflow builds the site for every pull request that touches `crates/` or `website/`.

It is served at https://hermet.build (the Worker `hermet-website` on Cloudflare; `website/README.md` says how). It is
published in two ways, and only these:

- **with a release**: the Release workflow publishes the site of the released commit after it has made the release;
- **the site alone**: run the Website workflow by hand on `main` (`workflow: .github/workflows/website.yml   ref: main`),
  for a correction that should not wait for a release.
  Not while `main` shows something the last release does not have (a setting renamed, a new one): the page would
  give an install line whose command does not match its examples. Such a site waits for the release.

Merging a change to `website/` publishes nothing by itself.
