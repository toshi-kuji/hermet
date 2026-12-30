# examples/queue

Background jobs with Cloudflare Queues. A form puts jobs into a queue and answers at once; a consumer in the same Worker
runs them afterwards, and Cloudflare delivers a job again when the consumer fails. A second consumer receives the jobs
the first one gave up on. The page shows each job's state and how many times it was delivered.

Nothing a visitor types is stored or shown: a job is its number and one of two kinds, one that succeeds and one that
fails every time.

| File | What it is |
|---|---|
| `cloudflare.rs` | The binding that sends (`JOBS`); the two queues the site receives from (`RUN` on the jobs' queue with `max_retries(2)` and a dead letter queue, `GIVEN_UP` on that dead letter queue); the D1 database of the jobs (`LOG`); the brake at the form's entrance (`BRAKE`, Rate Limiting). Two modes: `default` (deployed; reads the database ID from the environment) and `local` (local storage and queues) |
| `src/manifest.rs` | The page `/`, `Form::at("/", jobs::enqueue)` with the brake, and the two consumers (`.consumer(RUN, jobs::run)`, `.consumer(GIVEN_UP, jobs::give_up)`) |
| `src/jobs.rs` | The message (`Job { id }`), the form's choices (plain Rust, tested natively), the form's handler and the two consumers |
| `src/lib.rs` | The entries of the Worker. `#[event(queue)]` hands each batch to `hermet::queue`. `hermet::bindings!` says that both queues carry a `jobs::Job`: sending another type, or a consumer that takes another type, does not compile |
| `src/pages/` | The page: the form and the latest jobs. It is not cached (`Cache::None`), because the jobs move on after the form's answer |
| `db/migrations/LOG/` | The table of the jobs |
| `tests/e2e.rs` | The whole flow on `hermet dev`, as a Rust test that `hermet dev exec` runs |

## What happens

1. `POST /`: Hermet checks that the POST comes from this site, then the brake (30 a minute for one client).
2. `jobs::enqueue` adds one row per chosen job in one D1 `batch`, and sends the rows' numbers to the queue in one batch
   (`ctx.queue(JOBS)?.send_batch(jobs)`). The answer is a 303 back to the page. It does not wait for the jobs.
3. Cloudflare delivers the messages to the Worker. Hermet calls `jobs::run` once per message, with the message read
   as `Job`.
   - A job of the kind that succeeds is set to "done", and `Ok(())` finishes its message.
   - A job of the kind that fails returns `Err(Retry::because(…))`. Only that message is delivered again; the other
     message of the batch is finished.
4. After 3 deliveries (the first and `max_retries(2)`), Cloudflare moves the failing message to the dead letter queue
   `hermet-queue-dead`. The site receives from that queue as well: `jobs::give_up` sets the job to "given up".

The message holds the row's number and nothing else. The row is where the job's state is, so a message that arrives
twice (Cloudflare delivers at least once) sets the same state twice, which changes nothing. The count of deliveries is
there for the page to show: a second delivery of a finished message adds to it.

If the send in step 2 fails, the answer is 500 and the rows stay "queued": nothing will run them, and the page shows
that. A site whose jobs must not be lost there would send the rows that are still queued again from a scheduled job.

## Try it locally

```sh
HERMET_MODE=local cargo test --locked -p hermet-queue   # the form's choices and the labels (3 tests)
hermet build --mode local
hermet dev --no-build --mode local                      # http://127.0.0.1:8787
hermet dev exec --mode local --fresh -- cargo test --test e2e -- --ignored   # the whole flow, on fresh local storage
```

`hermet dev exec` builds and starts the site, runs the command after `--` once the site answers, stops the site, and
ends with the command's exit status. The test reads the site's address from `HERMET_DEV_URL`, sends the form with a small
HTTP client (`ureq`, a dev-dependency), reads the table with `hermet dev d1` and puts messages in with `hermet dev queue`.
Without a running site it is skipped: it is `#[ignore]`d, and a plain `cargo test` prints the command that runs it.

`hermet dev` keeps the queues in memory and delivers by itself, without waiting: a retry comes again at once. It
prints every delivery:

```
hermet dev: queue hermet-queue-jobs (RUN): message 3f6c…, delivery 1 of 3: done
hermet dev: queue hermet-queue-jobs (RUN): message 9a41…, delivery 3 of 3: not done; moved to the dead letter queue hermet-queue-dead
hermet dev: queue hermet-queue-dead (GIVEN_UP): message 9a41…, delivery 1 of 4: done
```

(The message's ID is 32 characters, shortened here. The reason of a retry is the line before it, from Hermet's runtime.)

To put one message in by hand, from another terminal in this folder:

```sh
hermet dev queue RUN '{"id":1}' --mode local
```

It waits until the message is finished, and its exit status says how: 0 when the consumer finished it, 1 when it was
moved to the dead letter queue or dropped.

## Deploy it

`hermet deploy` uses queues that are there and creates none. Create the two queues and a D1 database once, at
Cloudflare (the dashboard, or Wrangler):

```sh
npx wrangler queues create hermet-queue-jobs
npx wrangler queues create hermet-queue-dead
```

Then, with the database's ID set (every `hermet` command reads `cloudflare.rs`, which needs it), apply the migration
and deploy:

```sh
export QUEUE_LOG_ID=…          # the ID of the D1 database
hermet d1 migrate LOG          # creates the table of the jobs (db/migrations/LOG)
hermet deploy
```

The deploy attaches the Worker to both queues with the declared settings. If one of the queues is not in the account,
or already has another Worker as its consumer, it stops before it writes anything. It removes the Worker from a queue
only where `cloudflare.rs` names the queue with `triggers::queue_detached(…)`, and it stops in the same way when the
Worker is the consumer of a queue the file does not name.

Not deployed as a demo. The deploy and the flow that `tests/e2e.rs` checks (a job that is done after one delivery, one that
is delivered 3 times and then given up through the dead letter queue) were run against Cloudflare by hand on
2026-12-09; CI checks the steps of `hermet deploy` for queues against a mock of the API
(`crates/hermet-cli/tests/deploy_mock.rs`).

The brake needs nothing set up at Cloudflare: its namespace (`"1003"` in `cloudflare.rs`) is a number of the site's
choosing. If the account already uses that number for another binding, change it, or the two share their counts.
