# examples/summaries

A model of Workers AI that summarizes what a visitor posts. The form saves the post and answers at once; a queue's
consumer asks the model afterwards and saves the summary in D1. A call that fails is made again by the queue, and a post
whose calls all failed is marked as given up.

| File | What it is |
|---|---|
| `cloudflare.rs` | The Workers AI binding (`AI`); the queue between the form and the model (`JOBS`, `SUMMARIZE`) and its dead letter queue (`GIVEN_UP`); the D1 database of the posts (`POSTS`); the brake at the form's entrance (`BRAKE`, Rate Limiting). Two modes: `default` (deployed; reads the database ID from the environment) and `local` (for `hermet dev`) |
| `src/manifest.rs` | The page `/`, `Form::at("/", summaries::add)` with the brake, and the two consumers |
| `src/summaries.rs` | The model's name, what it is sent and what is read from its answer (plain Rust, tested natively), the form's handler and the two consumers |
| `src/claim.rs` | The SQL that lets one delivery at a time ask the model for a post |
| `dev/ai.json` | What `hermet dev` answers in the model's place: a summary, a failure, and an answer without text |
| `src/pages/` | The page: the form and the latest 20 posts. It is not cached (`Cache::None`), because a summary arrives after the form's answer |
| `db/migrations/POSTS/` | The table of the posts |
| `tests/e2e.rs` | The whole flow on `hermet dev`, as a Rust test that `hermet dev exec` runs |

## What happens

1. `POST /`: Hermet checks that the POST comes from this site, then the brake (5 a minute for one client).
2. `summaries::add` refuses an empty post and one over 2000 characters, saves the post, sends its number to the queue,
   and answers with a 303 back to the page.
3. `summaries::summarize` receives the number. It calls the model only for a post that still waits for its summary and
   that no other delivery holds: Cloudflare can deliver a message more than once, also while the first delivery is at
   work, and a second call would be billed too. A delivery holds the post for a minute. One that was stopped halfway is
   therefore followed by the next, and an answer that arrives after another delivery has taken the post is not saved. A
   call that takes longer than the minute can still be made twice.
4. An error of the model, or an answer without text, has the message delivered again a minute later. After 3 deliveries
   (the first and `max_retries(2)`) it moves to the dead letter queue, where `summaries::give_up` marks the post.

A visitor's post can hold instructions for the model. The model has no tools here, and its answer is saved and shown as
text, so all such a post can change is its own summary.

## Try it locally

```sh
HERMET_MODE=local cargo test --locked -p hermet-summaries   # what the model is sent and answers (4 tests)
hermet dev --mode local                                     # http://127.0.0.1:8787
hermet dev exec --mode local --fresh -- cargo test --test e2e -- --ignored   # the whole flow, on fresh local storage
```

No model is called, and nothing is billed. Every post gets the summary written in `dev/ai.json`, except two:

- `The model is busy today.` gets the error 3040 each time. After 3 tries, the page shows the post as given up.
- `The model says nothing.` gets an answer without text, and ends the same way.

`hermet dev` does not wait between the tries. Change `dev/ai.json` while it runs, and the next call gets the new answer.

## Deploy it

Create the two queues and a D1 database once, at Cloudflare (the dashboard, or Wrangler). The AI binding needs nothing
created.

```sh
npx wrangler queues create hermet-summaries-jobs
npx wrangler queues create hermet-summaries-dead
export SUMMARIES_POSTS_ID=…    # the ID of the D1 database
hermet d1 migrate POSTS        # creates the table of the posts (db/migrations/POSTS)
hermet deploy
```

From then on each post is a call to the model, and Cloudflare bills it over the account's
[daily free allowance](https://developers.cloudflare.com/workers-ai/platform/pricing/). Anyone who can open the page can
cause calls: the brake holds one client back, not many of them together. For a public site, add a limit for the site as a
whole (`ctx.limit_exact`, as `examples/contact` does).

The model is `MODEL` in `src/summaries.rs`. Another model may take other input and answer in another shape: see its page
in [Cloudflare's list](https://developers.cloudflare.com/workers-ai/models/), then change `Input`, `Answer` and
`dev/ai.json`. Cloudflare retires models, and a call to one that is gone fails.

The brake's namespace (`"1013"` in `cloudflare.rs`) is a number of the site's choosing. If the account already uses that
number for another binding, change it, or the two share their counts.

This sample has not been deployed. Its input was sent to the real model by hand on 2026-12-30, through Cloudflare's REST
API and not through a Worker: the model answered with one sentence, in the shape `Answer` reads. The model writes its
reasoning first unless it is told not to, so the input turns that off (`enable_thinking`): the reasoning is billed too.
