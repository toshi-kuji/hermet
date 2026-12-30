# examples/inbox

A site that receives email. Each message goes to R2 as it arrives, and a queue hands it to a consumer afterwards. A
public page shows how many there are, and nothing that a message says.

| File | What it is |
|---|---|
| `cloudflare.rs` | The bucket of the messages (`MAIL`), the database (`DB`), the queue (`ARRIVED`) with its consumer (`READ`), and the brake (`BRAKE`, Rate Limiting) |
| `src/lib.rs` | The entries of the Worker. `#[event(email)]` hands each message to `hermet::incoming_email` |
| `src/manifest.rs` | The page, `.incoming_email(inbox::receive)` and `.consumer(READ, inbox::read)` |
| `src/inbox.rs` | The handler of incoming email, and the consumer |
| `db/migrations/DB/` | The table of the messages |
| `tests/e2e.rs` | The whole flow on `hermet dev`, as a Rust test that `hermet dev exec` runs |

## What happens

1. A message for another address than `inbox@example.com` is rejected for good (`message.set_reject`), and the sender is
   told why. More than ten messages a minute from one address are a temporary failure.
2. The handler makes a row in D1, or finds the one that is there: a row is unique by recipient, sender and
   `Message-ID`. Its number names the object in R2 (`messages/1.eml`).
3. The message is streamed to R2, so the Worker never holds the whole of it. Then the row's number goes to the queue, and
   the row says "stored".
4. The consumer is the place for the slow work. Here it only looks that the message is there, and marks it as read.

If a step fails, the handler returns an `Err`, and the sender's server may send the message again. The second run finds
the row and does the same steps under the same number. A message that is already stored is accepted, and nothing is done.

A message without a `Message-ID` cannot be told from another one, so it is a new row each time it arrives. If its first
delivery failed, that row stays "arriving".

A sender who uses a `Message-ID` twice for two messages loses the second one. A site that must keep both can store
every delivery, and sort out the doubles later.

## Try it locally

```sh
hermet dev                                         # http://127.0.0.1:8787
printf 'Message-ID: <1@example.org>\r\nSubject: Hello\r\n\r\nHello\r\n' > /tmp/hello.eml
hermet dev email /tmp/hello.eml --from visitor@example.org --to inbox@example.com   # in another terminal
hermet dev exec --fresh -- cargo test --test e2e -- --ignored                       # the whole flow
```

Run the `hermet dev email` line twice: the second time the message is accepted, and the page still shows one.

## On Cloudflare

Not deployed, and not tried with real email. `cloudflare.rs` names a bucket, a database and a queue that do not exist.
For a site of your own, create them, put your address in `src/inbox.rs`, and deploy. Then turn on Email Routing for the
domain in the Cloudflare dashboard, and add a routing rule for the address with the action "Send to a Worker".
`hermet deploy` does not read or change the rules.
