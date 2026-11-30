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
crate under `crates/` has that version. Before releasing a new version: set `version` in every `crates/*/Cargo.toml`,
update the two `Cargo.lock` files (the root one and `crates/hermet-cli/Cargo.lock`), and change the tag in the README's
install line. `hermet new` writes a new site's dependency on Hermet at the tag of the CLI's own version, so the tag and
the crates' version must be the same.
