# CI examples: deploying a Hermet site from GitHub Actions

These example workflows deploy the samples in this repository. GitHub Actions only runs workflows under
`.github/workflows/`, so the copies here do not run.

Each one builds in one job (`hermet build`, no token), hands the build to a second job as an artifact, and deploys it
there with `hermet deploy --no-build`: neither Node.js nor Wrangler is used. To use one, copy it to
`.github/workflows/` of your repository, change the folder and the names to your site's, and set the repository
secrets it reads (`CLOUDFLARE_API_TOKEN`, and the account in `CLOUDFLARE_ACCOUNT_ID` or in `cloudflare.rs`). They use
the composite action `.github/actions/hermet-tools` of this repository to install Rust and `hermet`. If you install
the CLI another way, keep the deploy job on a fresh runner without restoring a shared cache.

Copy [stage-deploy.py](../../.github/scripts/stage-deploy.py) to `.github/scripts/` too. The deploy job downloads
the artifact to `$RUNNER_TEMP/site-build`. Before any step uses the Cloudflare token, the script checks the
download and copies only `build/`, `.hermet/build-record.json` and, when present, `.hermet/public/` into the
fresh site checkout. The law sample also needs `static/fonts/*.woff2` for its CSS checks (`--fonts`).
The configuration stays with the checkout. `hermet deploy --no-build` checks it and the outputs against the
build record. That check assumes a trusted build job, since the job produces both the files and the record.

`hermet build` starts the Worker it has built once in workerd, to check its manifest, before it writes the build record.
On a runner that does not have it yet, the build job downloads the pinned workerd once (about 50 MB, from the npm
registry, checked by SHA-256) to `~/.cache/hermet`; `HERMET_WORKERD_BIN` names one already on the machine instead. The
deploy job does not run it.

Every action from outside (`actions/checkout` and the like) is named by a full commit SHA, with its version in a
comment beside it: a tag can be moved to other code, a commit cannot. Keep that form when you copy one
(`.github/scripts/check-action-pins.rb` checks it here, and says how to move a pin).

In this repository Dependabot moves the pins of the workflows once a week (`.github/dependabot.yml`). It does not read
this folder, so the examples are moved by hand to the same commits in that pull request (the check stays red until
they are the same). In your repository, the same
`dependabot.yml` keeps the copied workflow up to date.

| File | Site |
|---|---|
| `deploy-min-form.yml` | `examples/min-form`: the smallest one |
| `deploy-guide.yml` | `examples/guide`: static generation |
| `deploy-shop.yml` | `examples/shop`: two modes, D1 and KV |
| `deploy-law.yml` | `examples/law`: D1, KV and R2 |
| `deploy-status.yml` | `examples/status`: a scheduled job, migrations applied before the deploy |
| `deploy-knowledge-base.yml` | `examples/knowledge-base`: one D1 database and KV, migrations checked before the deploy |
