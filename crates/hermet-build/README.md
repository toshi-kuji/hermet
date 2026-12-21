# hermet-build

The build-time part of [Hermet](https://hermet.build), a Rust web framework for Cloudflare Workers.

A site calls it from its `build.rs`. It checks the site's HTML templates, CSS, JavaScript and configuration, extracts the JavaScript of Client Islands, builds the Content Security Policy from hashes, and writes the generated code the site includes. The `hermet` command ([hermet-cli](https://crates.io/crates/hermet-cli)) uses the same checks.

You do not add this crate by hand: `hermet new` writes a site whose `build.rs` and `Cargo.toml` already use it. To start, install the command:

```sh
cargo install hermet-cli --locked
```

## Links

- Website and guide: <https://hermet.build>
- Repository and full documentation: <https://github.com/toshi-kuji/hermet>

Hermet is under active development and its API will change. License: MIT.
