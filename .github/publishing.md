# Publishing from main

The Release and Website workflows use two GitHub environments. Only a manual run on
`main` can publish. A release calls Website after the CLI smoke test. Running Website
on its own uses the same deploy job.

## Before merging the switch

In **Settings → Environments**, create both environments. For each, set **Deployment
branches and tags** to **Selected branches and tags** and add one rule of type **Branch**
with the exact name `main`. Leave the tag list empty. Check the rules before adding
any secrets. A workflow that names a missing environment can create it with no restrictions.

| Environment | Credential | Used by |
| --- | --- | --- |
| `crates-io` | None (crates.io Trusted Publishing via GitHub OIDC) | The `publish` job in `publish-crate.yml` for each of the four crates |
| `website-production` | `WEBSITE_CLOUDFLARE_API_TOKEN` environment secret | The Website deploy job for `hermet-website` |

### crates.io Trusted Publishing

Configure a Trusted Publishing policy on crates.io (**Crate → Settings → Trusted Publishing → GitHub Actions**) for all four published crates before running the next release:

- `hermet-syntax`
- `hermet-config`
- `hermet-build`
- `hermet-cli`

Use these exact settings for each crate:

| Field | Value |
| --- | --- |
| Publisher | GitHub Actions |
| Repository owner | `toshi-kuji` |
| Repository name | `hermet` |
| Workflow filename | `release.yml` |
| Environment name | `crates-io` |

Use `release.yml` (the top-level workflow that calls `publish-crate.yml`), because crates.io validates the `workflow_ref` claim in the GitHub OIDC token. Each `publish` job in `publish-crate.yml` runs in `environment: crates-io` with `id-token: write`, exchanges the GitHub OIDC token for a short-lived crates.io token via `rust-lang/crates-io-auth-action`, passes that token as `CARGO_REGISTRY_TOKEN` only to the upload step, and revokes it when the job completes. The `release` tagging job does not mount `environment: crates-io` and runs with `contents: write` only.

### Cloudflare website deployment

For Cloudflare, scope `WEBSITE_CLOUDFLARE_API_TOKEN` to updating the existing `hermet-website`
Worker. Select **Workers Editor** and restrict the resource to that Worker in
[Cloudflare's permission policy](https://developers.cloudflare.com/workers/authorization/workers/).
The deployment leaves its domain assignment in place, so it needs no route changes.
The deploy job runs the pinned CLI and evaluates `cloudflare.rs`. Review changes to
that configuration, the CLI and its locked dependencies before deployment. Keep `CLOUDFLARE_ACCOUNT_ID`
as a repository variable.

Keep `WEBSITE_CLOUDFLARE_API_TOKEN` exclusive to the `website-production` environment. GitHub can
resolve a missing environment secret from a repository or organization secret with the same name.
The deploy step still passes `CLOUDFLARE_API_TOKEN` to the CLI.

The branch rule applies to any job using the environment from `main`. Review changes
to workflows and the code they run before merging. The workflow's own branch checks
do not set the GitHub rules.

## Cutover

1. Configure the crates.io Trusted Publishing policy above for `hermet-syntax`,
   `hermet-config`, `hermet-build`, and `hermet-cli`, and check that the `crates-io`
   and `website-production` environments in GitHub Settings restrict deployments to `main`.
2. After merge, check that the push to `main` builds the site and skips the deploy.
   On the next intended Website run, check the deployment uses `website-production`.
   On the next planned release, check that the `release` tagging job does not use
   `crates-io` and that each crate's `publish` job uses `crates-io` to mint a short-lived
   OIDC token. Trusted Publishing policies are not tested before tagging; the first OIDC
   exchange happens during the first crate upload.
3. Delete the static `CRATES_IO_PUBLISH_TOKEN` secret from the `crates-io` environment in
   **Settings → Environments → crates-io** and revoke the corresponding API token on
   crates.io. Also remove any legacy repository secrets (`CARGO_REGISTRY_TOKEN`,
   `CLOUDFLARE_API_TOKEN`) if they still exist. Until removed, repository secrets remain
   available to other eligible workflows independently of the environment rules.

If a Trusted Publishing policy is missing or misconfigured, the release tag stands and the
failed upload stops before the website is published. Fix the crates.io policy and choose
**Re-run failed jobs** to mint a fresh token and finish publishing. A missing website secret
stops the deploy and leaves any published release intact. Correct the environment
settings and re-run the failed jobs.
