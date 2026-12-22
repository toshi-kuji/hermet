# hermet-syntax

Template, CSS and HTML parsing of [Hermet](https://hermet.build), a Rust web framework for Cloudflare Workers.

This crate is shared by Hermet's macros, its build ([hermet-build](https://crates.io/crates/hermet-build)) and its command ([hermet-cli](https://crates.io/crates/hermet-cli)). It has no dependencies. It is an internal part of Hermet: a site does not use it directly, and its API follows what those crates need.

To use Hermet, install the command:

```sh
cargo install hermet-cli --locked
```

## Links

- Website and guide: <https://hermet.build>
- Repository and full documentation: <https://github.com/toshi-kuji/hermet>

Hermet is under active development and its API will change. License: MIT.
