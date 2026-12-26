# hermet-cli

The `hermet` command of [Hermet](https://hermet.build), a Rust web framework for Cloudflare Workers: server-rendered HTML that is cached, personal parts streamed apart from it (Server Islands), and small components in the browser (Client Islands).

## Install

```sh
rustup target add wasm32-unknown-unknown
cargo install hermet-cli --locked
```

## Use

```sh
hermet new my-site    # create a site
cd my-site
hermet dev            # build it and serve it at http://127.0.0.1:8787
```

| Command | What it does |
| --- | --- |
| `hermet new` | Creates a minimal site |
| `hermet check` | Checks the site's HTML, CSS, JavaScript and configuration |
| `hermet build` | Runs the checks, builds the Worker and its public files, and starts the Worker once to check its manifest |
| `hermet dev` | Builds and serves the site on your machine, with local stand-ins for D1, KV and R2 |
| `hermet deploy` | Deploys the site to Cloudflare |

No Node.js, npm or Wrangler is needed. `hermet --help` lists the commands, and `hermet <command> --help` the options of one. The guide at <https://hermet.build/guide> starts from here.

The site you create depends on the Hermet runtime from the repository, at the tag of this command's version (`hermet new` writes that): the runtime is not on crates.io yet.

## Links

- Website and guide: <https://hermet.build>
- Repository and full documentation: <https://github.com/toshi-kuji/hermet>

Hermet is under active development and its API will change. License: MIT.
