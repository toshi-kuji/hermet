# examples/contact

A contact form that notifies the owner by email, through Cloudflare Email Service. The visitor writes a name and a
message; the site sends them to one fixed inbox and shows a thank-you page. Nothing else is stored.

`examples/min-form` is the same form without email and without storage. Start there for the form itself.

| File | What it is |
|---|---|
| `cloudflare.rs` | The binding that sends (`MAIL`), restricted to the owner's address and the site's sender; the D1 database of the count (`LIMITS`); the brake at the form's entrance (`BRAKE`, Rate Limiting); the two addresses as variables. Two modes: `default` (deployed; reads the addresses and the database ID from the environment) and `local` (addresses at `example.com`, local storage) |
| `src/manifest.rs` | `/` and `/thanks`, and `Form::at("/", contact::receive)` with the brake declared on it (`.limit(Limit::brake(BRAKE).per_client())`) |
| `src/contact.rs` | The checks of the input, the text of the email (plain Rust, tested natively), and the handler, which counts the emails with `deps.limit_exact` |
| `src/pages/` | The two views and their HTML. The contact page is also the page shown again when the input is not accepted |
| `db/migrations/LIMITS/` | The table of the count: `0002_hermet_limits.sql` makes the table of Hermet's exact limit (`hermet::LIMITS_TABLE_SQL`). The table of `0001_sends.sql`, which the sample kept by itself before `Limit::exact` was there, is no longer used; it stays for a site deployed before (see "Upgrading a deployed site") |
| `tests/local.py` | The form on `hermet dev`: the email that is kept, the answers that send none, the limit, and the brake |

## What happens on a POST

1. Hermet checks that the POST comes from this site (its Origin) before the handler runs.
2. The brake: the form declares `Limit::brake(BRAKE).per_client()`, a Rate Limiting binding of 30 a minute for one
   client (the connecting IP). Past it Hermet answers 429 before the body is read. It slows down one client that
   floods the form. It does not hold a number: Cloudflare counts approximately, and more than 30 can pass.
3. `contact::receive` checks the fields, as `examples/min-form` does. Input that is not accepted gets the contact page
   again (422, `Reject::Invalid`) and uses none of the allowance below.
4. One send is taken from the hour's number, with Hermet's exact limit, counted in D1 under the recipient's address:

   ```rust
   deps.limit_exact(Limit::exact(LIMITS, SENDS_PER_WINDOW, Per::Hour), &to).await?;
   ```

   The statement that checks the count is the one that adds to it, so two requests at once cannot both take the last
   place. At the limit (20 in each hour that starts at :00) nothing is written, so a flood past the limit does not
   become a flood of writes. The form then answers 429 with `Retry-After`, the seconds to the end of the hour, and
   sends nothing. The count starts again with each hour, so across the end of an hour up to 40 can be sent in a
   short time. The call is in the handler and not declared on the route, so that input that is not accepted (422)
   uses none of the number.
5. The email is sent with `deps.email(MAIL)?` and the workers-rs `SendEmailBuilder`. If Cloudflare refuses it, its
   `code` goes to the log and the answer is 500. The place taken stays used.
6. On success the answer is a 303 to `/thanks`.

## What a visitor can and cannot reach

- The recipient, the sender and the subject are the site's own. The visitor's name and message go into the body, as
  plain text; a line break in the name becomes a space there.
- The binding is restricted in `cloudflare.rs` (`destination_address`, `allowed_sender_addresses`), so Cloudflare
  refuses any other recipient or sender whatever the code does.
- The count limits how many emails reach the inbox, and how much of the account's sending allowance the form can use.
  It is per recipient, not per visitor: at the limit the form is closed to everyone until the hour ends.
- The brake is per client and the count is per recipient. A shared IP can be slowed down by a neighbour's flood for a
  minute; the number of emails is held for the inbox whoever sends.

## Try it locally

```sh
HERMET_MODE=local cargo test --locked -p hermet-contact   # the checks, the email's text, the migration (6 tests)
hermet build --mode local
hermet dev --no-build --mode local                        # http://127.0.0.1:8787
sh ../../scripts/with-hermet-dev.sh 8794 / local python3 tests/local.py   # 16 checks, on fresh local storage
```

`hermet dev` sends nothing. Each email is logged and kept as a JSON file under `.hermet/dev/local/mail/MAIL/`.
It counts the brake exactly (the 31st POST in a minute gets 429), which Cloudflare does not.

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

### Upgrading a deployed site

A site deployed before the sample used `Limit::exact` counts in the table `sends`. The new Worker counts in
`hermet_limits`. The count of the current hour is not carried over (the new table holds the SHA-256 of the key, which
SQL in D1 cannot compute), so the hour of the change can pass up to 20 emails more than the limit.

1. `hermet d1 migrate LIMITS`. It only adds `hermet_limits`. `sends` stays, so the Worker that is live keeps counting
   until the new one is deployed, and after a deploy that fails.
2. `hermet deploy`. To keep the hour's number exact, deploy just after an hour begins (:00 UTC), when the old count
   is at its start as well.
3. To go back, deploy the previous version: its table is still there. Its count of the hours in between is empty, so
   the same one-hour allowance applies.
4. When the new Worker has run for an hour and you will not go back, the old table can go:
   `DROP TABLE sends;` in a migration of your own.
The brake needs nothing set up at Cloudflare: its namespace (`"1001"` in `cloudflare.rs`) is a number of the site's
choosing. If the account already uses that number for another binding, change it, or the two share their counts.
