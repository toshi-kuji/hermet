# hermet-config

A site's Cloudflare configuration written in Rust, for [Hermet](https://hermet.build), a Rust web framework for Cloudflare Workers.

A Hermet site has one file, `cloudflare.rs`, instead of `wrangler.toml`: the Worker's name, its bindings (D1, KV, R2), cron triggers, custom domains and modes are ordinary Rust, built with the types of this crate (`Site`, `Config`, `Worker`, and the others). The settings and their names follow Cloudflare's own `cloudflare.config.ts` (`env` with `bindings`, `triggers`, `domains`). Hermet evaluates the file on the build machine, never in the Worker's Wasm, and adds the settings a site must not get wrong (the cache settings of its two entrypoints, `main`, the public directory).

You do not add this crate by hand: `hermet new` writes a site with a `cloudflare.rs` that uses it. To start, install the command ([hermet-cli](https://crates.io/crates/hermet-cli)):

```sh
cargo install hermet-cli --locked
```

## Links

- Website and guide: <https://hermet.build>
- Repository and full documentation: <https://github.com/toshi-kuji/hermet>

Hermet is under active development and its API will change. License: MIT.
