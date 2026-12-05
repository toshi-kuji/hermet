# examples/contact

A contact form that notifies the owner by email, through Cloudflare Email Service. The visitor writes a name and a
message; the site sends them to one fixed inbox and shows a thank-you page. Nothing else is stored.

`examples/min-form` is the same form without email and without storage. Start there for the form itself.

| File | What it is |
|---|---|
| `cloudflare.rs` | The binding that sends (`MAIL`), restricted to the owner's address and the site's sender; the D1 database of the count (`LIMITS`); the two addresses as variables. Two modes: `default` (deployed; reads the addresses and the database ID from the environment) and `local` (addresses at `example.com`, local storage) |
| `src/manifest.rs` | `/` and `/thanks`, and `Form::at("/", contact::receive)` |
| `src/contact.rs` | The checks of the input, the text of the email, the time window (plain Rust, tested natively), and the handler |
| `src/pages/` | The two views and their HTML. The contact page is also the page shown again when the input is not accepted |
| `db/migrations/LIMITS/0001_sends.sql` | The table of the count |
| `tests/local.py` | The form on `hermet dev`: the email that is kept, the answers that send none, and the limit |

## What happens on a POST

1. Hermet checks that the POST comes from this site (its Origin) before the handler runs.
2. `contact::receive` checks the fields, as `examples/min-form` does. Input that is not accepted gets the contact page
   again (422, `Reject::Invalid`) and uses none of the allowance below.
3. One send is reserved in D1. The table has one row per recipient and hour, and the reservation is one statement:

   ```sql
   INSERT INTO sends (recipient, window, count) VALUES (?1, ?2, 1)
   ON CONFLICT (recipient, window) DO UPDATE SET count = count + 1 WHERE count < ?3 RETURNING count
   ```

   A row comes back when the send was reserved. At the limit (20 an hour) the `WHERE` leaves the row as it is: nothing
   comes back and nothing is written, so a flood past the limit does not become a flood of writes. The form then
   answers 429 with `Retry-After`, the seconds to the end of the hour (`Reject::RetryAfter`), and sends nothing.
4. The email is sent with `deps.email(MAIL)?` and the workers-rs `SendEmailBuilder`. If Cloudflare refuses it, its
   `code` goes to the log and the answer is 500. The reserved send stays used.
5. On success the answer is a 303 to `/thanks`.

## What a visitor can and cannot reach

- The recipient, the sender and the subject are the site's own. The visitor's name and message go into the body, as
  plain text; a line break in the name becomes a space there.
- The binding is restricted in `cloudflare.rs` (`destination_address`, `allowed_sender_addresses`), so Cloudflare
  refuses any other recipient or sender whatever the code does.
- The count limits how many emails reach the inbox, and how much of the account's sending allowance the form can use.
  It is per recipient, not per visitor: at the limit the form is closed to everyone until the hour ends.

## Try it locally

```sh
HERMET_MODE=local cargo test --locked -p hermet-contact   # the checks, the email's text, the window (8 tests)
hermet build --mode local
hermet dev --no-build --mode local                        # http://127.0.0.1:8787
sh ../../scripts/with-hermet-dev.sh 8794 / local python3 tests/local.py   # 14 checks, on fresh local storage
```

`hermet dev` sends nothing. Each email is logged and kept as a JSON file under `.hermet/dev/local/mail/MAIL/`.

## Deploy it

At Cloudflare (dashboard, Email Service): verify the address the site sends to as a destination address, and set up the
sender's domain for Email Sending. Create a D1 database. Then, with the three variables set (every `hermet` command
reads `cloudflare.rs`, which needs them), apply the migration and deploy:

```sh
export CONTACT_FROM=contact@your-domain.example   # an address on the domain set up for sending
export CONTACT_TO=you@your-inbox.example          # the verified destination address
export CONTACT_LIMITS_ID=…                        # the ID of the D1 database
hermet d1 migrate LIMITS                          # creates the table of the count (db/migrations/LIMITS)
hermet deploy
```

On Workers Free a site sends to verified destination addresses only, which is all this sample needs.
