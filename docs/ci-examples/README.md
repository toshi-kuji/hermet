# CI examples: deploying a Hermet site from GitHub Actions

These example workflows deploy the samples in this repository. GitHub Actions only runs workflows under
`.github/workflows/`, so the copies here do not run.

Each workflow builds the site with `hermet build` on one runner and runs `hermet deploy --no-build` on another.
Only the steps that call Cloudflare receive the API token. Neither job restores a shared build cache.

## Install the CLI in your own repository

The examples below use this repository's local action, `.github/actions/hermet-tools`.
In a separate site repository, use these steps for the CLI in each job that needs it.
They assume an Ubuntu runner with Rust and jq, after checkout, with commands run
in the site's directory. If you cache Cargo's registry and Git sources, restore
them first. The build job still needs the Wasm target, worker-build and any tools
your site uses.

```yaml
      - name: Read the site's Hermet version
        id: hermet
        run: |
          version=$(cargo metadata --locked --format-version 1 |
            jq -er '[.packages[] | select(.name == "hermet-build") | .version] |
              if length == 1 then .[0] else error("expected exactly one hermet-build package") end')
          echo "version=$version" >> "$GITHUB_OUTPUT"
      - uses: actions/cache@55cc8345863c7cc4c66a329aec7e433d2d1c52a9 # v6.1.0
        id: cli
        with:
          path: ~/.cargo/bin/hermet
          key: hermet-cli-${{ runner.os }}-${{ runner.arch }}-${{ steps.hermet.outputs.version }}
      - name: Install the matching CLI
        if: steps.cli.outputs.cache-hit != 'true'
        env:
          VERSION: ${{ steps.hermet.outputs.version }}
        run: cargo install hermet-cli --version "=$VERSION" --locked --force
```

`cargo metadata --locked` checks the manifest against the lockfile. The job
stops if the lockfile needs updating or the dependency graph contains zero
or multiple copies of `hermet-build`. After `hermet update`, run `hermet check --full`
and `hermet build`, then commit `Cargo.toml` and `Cargo.lock` together.

The cache holds just the executable for this runner OS, architecture and version.
Use a trusted cache for deployment. Keep the Cloudflare token out of these steps
and supply it only when deploying.

## Set up a deployment

1. Copy the workflow to `.github/workflows/` and adjust the paths and names for your site. Copy
   [hermet-tools](../../.github/actions/hermet-tools/action.yml) with its directory if you use this repository's
   layout. Otherwise install the same pinned CLI on both fresh runners. Keep shared caches off for both jobs.
2. In **Settings → Environments**, create `production` before running the workflow. Under **Deployment branches
   and tags**, choose **Selected branches and tags**, add only the branch `main` and leave the tag list empty.
   If you publish from a different branch, update both the rule and the workflow's branch checks.
3. Store `PRODUCTION_CLOUDFLARE_API_TOKEN` only as a secret of that environment. Keep that name out of repository
   and organization secrets. Grant only the permissions your Worker and any D1 checks require.
   Set `CLOUDFLARE_ACCOUNT_ID` as a repository variable.
4. Copy the staging script as described below, review the workflow and run it manually on `main`.

## Limit deployment permissions

For an existing Worker, select **Workers Editor** and restrict the resource to the
Worker named by the selected mode in `cloudflare.rs`. See [Cloudflare Workers
permissions](https://developers.cloudflare.com/workers/authorization/workers/).
Provision a new Worker separately before assigning a Worker-specific token.
Grant additional permissions only for the resources the workflow actually uses,
such as its D1 migration checks. Changing routes or custom domains also requires
Workers Routes Write on the affected zones.

If you copy several workflows into one repository, give each Worker its own
environment or secret name and update the workflow references accordingly.
Review the pinned CLI, its locked dependencies and the site's configuration.
The deployment job runs the CLI and evaluates `cloudflare.rs` even with `--no-build`.

## Transfer the build

Copy [stage-deploy.mjs](../../.github/scripts/stage-deploy.mjs) to `.github/scripts/` too. It needs Node.js 22 or
later, which GitHub's runners have. The deploy job downloads
the artifact to `$RUNNER_TEMP/site-build`. Before any step uses the Cloudflare token, the script checks the
download and copies only `build/`, `.hermet/build-record.json` and, when present, `.hermet/public/` into the
fresh site checkout. The law sample also needs `assets/fonts/*.woff2` for its CSS checks (`--fonts`).
The configuration stays with the checkout. `hermet deploy --no-build` checks it and the outputs against the
build record. That check assumes a trusted build job, since the job produces both the files and the record.

`hermet build` starts the Worker it has built once in workerd, to check its manifest, before it writes the build record.
On a runner that does not have it yet, the build job downloads the pinned workerd once (about 50 MB, from the npm
registry, checked by SHA-256) to `~/.cache/hermet`; `HERMET_WORKERD_BIN` names one already on the machine instead. The
deploy job does not run it.

Every action from outside (`actions/checkout` and the like) is named by a full commit SHA, with its version in a
comment beside it: a tag can be moved to other code, a commit cannot. Keep that form when you copy one
(`.github/scripts/check-action-pins.mjs` checks it here, and says how to move a pin).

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
