# examples/status

A Hermet demo built on Cloudflare's public status data. **It is not a status page**: it is updated once a week and shows
seven services. For Cloudflare's actual status, see [cloudflarestatus.com](https://www.cloudflarestatus.com/). Every page
says so and links there.

## What it shows

One site that mixes where HTML is rendered:

| Path | Rendered | Manifest |
|---|---|---|
| `/help/reading/`, `/help/updates/` | at build time, served from Static Assets | `Page::prerender_each(pages::help::paths)` |
| `/` | on request, the same until the next deploy | `.until_deploy()` |
| `/status` | on request, cached for a day or until the job purges the tag `status` | `.cache(Cache::Ttl(86_400)).tags(…)` |
| `/status/live` | on request, checked with the Shared Renderer before every use | `.cache(Cache::None)` |

And where shared data lives (both declared in the manifest and only read by pages, through `Shared`):

- **D1 (`STATUS_DB`)**: the services' states. They must change at once, so they are in D1. The table `snapshots` keeps
  the last 10 runs of the job: run number n goes in slot n % 10, so the eleventh run overwrites the oldest
  (`db/migrations/STATUS_DB/0001_snapshots.sql`). `snapshot_services` holds each snapshot's seven states.
- **KV (`NOTICES`)**: the texts of the open incidents that touch a shown service (key `incidents`, JSON). They explain
  rather than decide anything, so they may lag a little.

## The weekly job

`src/job.rs` (`App::cron`, Mondays 04:23 UTC):

1. Reads `https://www.cloudflarestatus.com/api/v2/summary.json` (about 220 KB; the demo keeps seven of its ~480
   components: Workers, Workers KV, D1, R2, Workers Assets, CDN/Cache, CDN Cache Purge).
2. Writes the snapshot and its states to D1 in one batch (a transaction), with `context::Cron::shared_d1`.
   The same batch adds a purge of the tag `status` to the purge queue, so the cached page follows D1 even if a later
   step fails; `hermet::scheduled` processes the queue after the job.
3. Writes the incident texts to KV with `context::Cron::shared_kv`. If that fails, the job reports it, and the pages show the
   new states with the previous texts.

If the summary cannot be read, nothing is written and the last snapshot stays on the page.

The status pages read the snapshots and their states in one statement (a join): read separately and matched by slot, a
run in between could pair one snapshot's time with the states of the run that reused its slot.

### What production adds, and what to expect

- The purge clears the Shared Renderer's cached `/status`, so the next view renders the new snapshot from D1 at once.
- KV is eventually consistent: that render may still read last week's incident texts from KV and cache them with the
  page (for up to a day, or until the next purge). That is why the states are in D1 and only the texts in KV.

## Build, test and deploy (no Wrangler)

```sh
cargo test --locked -p hermet-status   # src/source.rs on a saved copy of the status JSON (tests/fixtures/)
hermet build                           # the Worker, and the help pages rendered natively (src/bin/render.rs)
```

Set up once, then deploy:

1. Create the storage (outside Hermet: Hermet binds storage that exists, it does not create it). This demo's were created
   with the Cloudflare API on 2026-11-27: the D1 database `hermet-status` and the KV namespace `hermet-status-notices`.
   Their IDs go in `cloudflare.rs`.
2. Create the tables: `CLOUDFLARE_API_TOKEN=… hermet d1 migrate STATUS_DB` applies `db/migrations/STATUS_DB/` in order
   (`--plan` shows the database and what it would apply, and writes nothing). Running it again applies only new files.
3. Deploy with `docs/ci-examples/deploy-status.yml` (manual; `hermet deploy --no-build`).

There is no seed data: the first snapshot is the job's first run (Monday 04:23 UTC), and until then the status pages say
there is none yet. (On 2026-11-27 the first snapshot was written by hand, with the job's SQL, through the API.)

How the history was checked (2026-11-27): the SQL of `src/job.rs` run 12 times in SQLite keeps runs 3 to 12; and once on
Cloudflare, with the job every minute for a few minutes, run 11 replaced run 1 in its slot and 10 snapshots of 7 states
each remained. That first deployment ran the job on the production Worker and D1, so it replaced the history; the
snapshots it left were deleted afterwards. There is no such mode in `cloudflare.rs` any more: a check of the job's timing
would need its own Worker, D1 and KV.

## Local run

`hermet dev` serves the site on workerd with local D1 and KV (no Wrangler). At start it applies
`db/migrations/STATUS_DB/` to the local D1, so the status pages say there is no snapshot yet. The cron trigger is not
fired on its schedule: `hermet dev cron`, from another terminal, runs the weekly job once. It reads the live status JSON
from cloudflarestatus.com and writes the local D1 and KV, never Cloudflare's.
