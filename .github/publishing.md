# Publishing from main

The Release and Website workflows use two GitHub environments. Only a manual run on
`main` can publish. A release calls Website after the CLI smoke test. Running Website
on its own uses the same deploy job.

## Before merging the switch

In **Settings → Environments**, create both environments. For each, set **Deployment
branches and tags** to **Selected branches and tags** and add one rule of type **Branch**
with the exact name `main`. Leave the tag list empty. Check the rules before adding
any secrets. A workflow that names a missing environment can create it with no restrictions.

| Environment | Environment secret | Used by |
| --- | --- | --- |
| `crates-io` | `CRATES_IO_PUBLISH_TOKEN` | The release's token check before tagging and the upload of each of the four crates |
| `website-production` | `WEBSITE_CLOUDFLARE_API_TOKEN` | The Website deploy job for `hermet-website` |

Use a crates.io token scoped to publishing `hermet-syntax`, `hermet-config`, `hermet-build`
and `hermet-cli`. For Cloudflare, scope the token to updating the existing `hermet-website`
Worker. Select **Workers Editor** and restrict the resource to that Worker in
[Cloudflare's permission policy](https://developers.cloudflare.com/workers/authorization/workers/).
The deployment leaves its domain assignment in place, so it needs no route changes.
The deploy job runs the pinned CLI and evaluates `cloudflare.rs`. Review changes to
that configuration, the CLI and its locked dependencies before deployment. Keep `CLOUDFLARE_ACCOUNT_ID`
as a repository variable.

Keep the two new names exclusive to their environments. GitHub can resolve a missing
environment secret from a repository or organization secret with the same name.
The CLI still receives the usual environment variables `CARGO_REGISTRY_TOKEN` and
`CLOUDFLARE_API_TOKEN` in the steps that need them.

The branch rule applies to any job using the environment from `main`. Review changes
to workflows and the code they run before merging. The workflow's own branch checks
do not set the GitHub rules.

## The 0.15.1 release

0.15.1 is released from the branch `release/0.15.1`, because `main` has changes for 0.16.0. The
workflows on that branch allow it by name. Before the release, add a second **Branch** rule with the
exact name `release/0.15.1` to both environments. Remove it from both when the release and the website
are published.

## Cutover

1. Check both branch rules and secret names in Settings. Let any old publication runs
   finish before switching. New tokens allow the old ones to be retired independently.
2. After merge, check that the push to `main` builds the site and skips the deploy.
   On the next intended Website run, check the deployment uses `website-production`.
   On the next planned release, check the tag and upload jobs use `crates-io`.
   The token check before tagging checks presence only. Only an upload confirms permission.
3. Remove the old repository secrets `CARGO_REGISTRY_TOKEN` and `CLOUDFLARE_API_TOKEN`
   as soon as their replacements are verified. Retire the old tokens at their providers
   if they were replaced. Until removed, repository secrets remain available to other
   eligible workflows independently of the environment rules.

A missing crates.io secret stops the release before the tag. A missing website secret
stops the deploy and leaves any published release intact. Correct the environment
settings and re-run the failed jobs.
