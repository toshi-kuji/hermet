# Checking a new Wrangler

[Check for a new Wrangler and workerd](../workflows/workerd.yml) runs on Mondays at
04:27 UTC. To run it sooner, select **Run workflow** on main. Pull requests
that change the updater run its offline tests only.

The workflow reads Wrangler's npm `latest` tag and requires an exact stable
version of its workerd dependency. It checks the registry's SHA-512 integrity
for all five archives before computing two SHA-256 values per platform, one for the archive and one for the executable it contains.
It checks a new Wrangler even when workerd has stayed at the same version.

Two read-only jobs run on Linux x64:

- Record the new Wrangler's answers in temporary folders and run Hermet's
  public file, D1, R2 and KV tests with the candidate workerd. Both must match
  the checked-in answers. Look in the comparison log for differences.
- Apply the candidate pins, run the CLI tests, and run the manifest test
  with real tools and an empty workerd cache.

A failed check stops publication. Investigate a difference before changing
Hermet or its fixtures. The workflow never updates the fixtures or merges a PR.
The version named in the comparison scripts is the source of the fixtures. It
moves with a release ([cloudflare-baseline.md](cloudflare-baseline.md)).

Only the proposal job on main can push and open a PR. In **Settings → Actions →
General → Workflow permissions**, the repository must allow GitHub Actions to
create pull requests. If creation failed after the push, rerun the failed job.
It reuses an identical tree and refuses to overwrite other changes. An existing
PR, even a closed one, suppresses a second proposal only if it comes from the
same release branch in this repository and targets `main`.

After opening a PR the updater dispatches **CI** only on the proposal branch.
The dispatch job verifies the branch name and commit before starting CI.
It has Actions write access and does not check out code. A repeat run that
finds an existing PR skips the dispatch.

GitHub may still show the original pull request events waiting for approval.
Check the separate CI run for the proposed SHA. A successful dispatch only
means GitHub accepted the request. If dispatch fails, rerun that job.
