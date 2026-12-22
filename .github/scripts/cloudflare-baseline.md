# The Cloudflare versions of a release

Every release records which Cloudflare versions it was tested against, in
`.github/cloudflare-baseline.json`:

- the latest stable Wrangler when the release pull request was prepared;
- the exact workerd that Wrangler ships, which is also the one Hermet pins;
- the latest stable `@cloudflare/config`, the reference for `cloudflare.rs`.

The file is made in the release pull request. Between releases it stays as the
last release left it, and the weekly workerd update does not change it.

## In a release pull request

1. Set the new version in the crates, then run **Cloudflare baseline of a
   release** ([cloudflare-baseline.yml](../workflows/cloudflare-baseline.yml))
   on the branch of the pull request. For the first release with a baseline,
   give the `@cloudflare/config` version to compare with. Later releases take it
   from the snapshot of the release before, and another version is refused.
2. Download the artifact `cloudflare-baseline` and apply the patch with
   `git apply baseline.patch`. It has the snapshot, the workerd pin, the places
   that name the comparison version, and Wrangler's answers. Review every
   difference in the `expected.txt` files before committing them. If the last
   step of the run failed, Hermet differs from the new answers: fix that first.
3. Read `cloudflare-config.diff`, what changed in the settings of
   `cloudflare.config.ts` since the last release. Write a decision for each
   relevant change in `configuration_review.changes`:

   ```json
   { "change": "Queue consumers: retryDelay", "decision": "supported" }
   { "change": "Containers", "decision": "omitted", "reason": "Hermet runs no containers." }
   { "change": "Pipelines binding", "decision": "deferred", "issue": "https://github.com/toshi-kuji/hermet/issues/1" }
   ```

   A new setting upstream does not have to be supported in the release. When the
   file changed and nothing in it matters to Hermet, write one entry that says so.
4. `next-steps.txt` lists the lines that still name the previous Wrangler. They
   say what was read or tried with it. Change one only after looking again.
5. Put `summary.md` in the pull request: the versions and a link to the results.
   After the review, `python3 .github/scripts/cloudflare-baseline.py summary`
   prints it with the decisions.

The same steps work without the workflow: `capture`, `run.sh record` for each of
the four suites in `crates/hermet-cli/tests`, and `compared`. The commands are
described at the top of [cloudflare-baseline.py](cloudflare-baseline.py). Node.js
is needed for Wrangler only.

## What is checked

- On a pull request that changes the version or the snapshot, **Release checks**
  asks the npm registry whether the versions were the latest stable ones at
  `captured_at`, and whether that Wrangler ships that workerd. A release that
  comes out later does not change the answer.
- The same workflow, and the Release workflow before it makes the tag, check the
  snapshot against the repository without asking any server: it is of this
  release, the pin and the comparison version are the same, the answers are the
  ones that were recorded, and the configuration is reviewed.

## Taking newer versions

The snapshot is kept for the whole review. To replace it, for example for a
security fix, run the workflow with a reason in **refresh**. The reason and the
replaced versions stay in the file. If the weekly update moved the workerd pin
after the snapshot, the check asks for this too.
