# Checking pages kept across deploys

Run `node --test tests/cleanup.mjs` offline to check Worker cleanup. For the cache checks on
`hermet dev`, see [tests/local.mjs](tests/local.mjs).
For two versions of the Worker at once, as while a deploy spreads, see [tests/versions.mjs](tests/versions.mjs).

## Seven deployments on Cloudflare

Use a dedicated test account with workers.dev enabled. The test pages are public while
the checks run. The runner sets a random Worker secret after the first deployment.
`POST /purge` refuses requests without that key, including before it is set.

From this directory, set `CLOUDFLARE_ACCOUNT_ID` explicitly and supply
`CLOUDFLARE_API_TOKEN` through your environment. The token needs permission to deploy,
read settings, set a secret and delete Workers in that account. Use Node.js 22 or later,
curl and hermet on PATH (or set `HERMET` to its path). Start with a clean checkout and
run one check at a time per checkout. It edits `src/pages/stamp.html` temporarily.

```sh
node tests/deploys.mjs
```

Keep the printed Worker name and `KEEP_CHECK_RUN` marker. On success or failure the runner
checks that marker before deleting the temporary Worker and verifies its absence through
the API. For an interruption, press Ctrl+C once and wait for `Verified absent`. The current
command may take time to finish. A new run gets a new name and cannot clean up an old run.

## If cleanup is unconfirmed

After a forced stop, network failure or missing confirmation, wait for any deployment to
finish. Open **Workers & Pages** in the test account and find the exact name from the run.
Check **Settings → Variables and Secrets** for the matching `KEEP_CHECK_RUN`. If both match,
delete that Worker under **Settings → General** and refresh the Workers list to confirm
the name is gone. If the marker is different or cannot be checked, leave the Worker in
place and ask the account owner to verify its origin. Never delete by prefix alone.
Check `git diff -- src/pages/stamp.html` and undo the test's wording change if it remains.
