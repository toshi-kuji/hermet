# Checking a new Wrangler

[Check for a new Wrangler and workerd](../workflows/workerd.yml) runs on Mondays at
04:27 UTC. To run it sooner, select **Run workflow** on main. Pull requests
that change the updater run its offline tests only.

The workflow reads Wrangler's npm `latest` tag and requires an exact stable
version of its workerd dependency. It checks the registry's SHA-512 integrity
for all five archives before computing the SHA-256 values Hermet pins.
It checks a new Wrangler even when workerd has stayed at the same version.

Two read-only jobs run on Linux x64:

- Record the new Wrangler's answers in temporary folders and run Hermet's
  public file, D1, R2 and KV tests with the candidate workerd. Both must match
  the checked-in answers. Look in the comparison log for differences.
- Apply the candidate pins, run the CLI tests, and run the manifest test
  with real tools and an empty workerd cache.

A failed check stops publication. Investigate a difference before changing
Hermet or its fixtures. The workflow never updates the fixtures or merges a PR.
The version named in the comparison scripts is the source of the fixtures.

Only the proposal job on main can push and open a PR. In **Settings → Actions →
General → Workflow permissions**, the repository must allow GitHub Actions to
create pull requests. If creation failed after the push, rerun the failed job.
It reuses an identical tree and refuses to overwrite other changes. An existing
PR for that release, even a closed one, suppresses a second proposal.

After opening a PR the updater dispatches **CI** and **Website** on the
proposal branch. The dispatch jobs check that the branch still points to the
proposed commit. They have Actions write access and do not check out code.
Website only publishes on main. A repeat run that finds an existing PR skips
both dispatches.

GitHub may still show the original pull request events waiting for approval.
Check the separate workflow runs for the proposed SHA. A successful dispatch
only means GitHub accepted the request. If a dispatch fails, rerun that job.
For **CLI on macOS and Windows**, use **Run workflow** on the proposal branch
before merging.
