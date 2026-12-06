# examples/sign-in

Signing in with a one-time code sent by email, through Cloudflare Email Service. The visitor gives an email address,
the site sends a code of six digits to it, and typing the code starts a session. No password is stored.

| File | What it is |
|---|---|
| `cloudflare.rs` | The binding that sends (`MAIL`: any recipient, the site's sender only), the D1 database (`DB`), the session store (`SESSIONS`), the brake at the forms' entrance (`BRAKE`, Rate Limiting) and the sender's address. Two modes: `default` (deployed; reads the sender and the IDs from the environment) and `local` (a sender at `example.com`, local storage) |
| `src/manifest.rs` | The top page, the sign-in flow (`.sign_in(EmailSignIn::new(DB, MAIL)…)`: its two pages and the form behind each), the page for members and the form that signs out |
| `src/members.rs` | The member type, the text of the email, and who an address is (`of`: the member row of the address, made the first time it signs in) |
| `src/pages/` | The views and their HTML. The two pages with a form are also the pages shown again when the input is not accepted |
| `db/migrations/DB/` | The members, the table of Hermet's exact limit (`hermet::LIMITS_TABLE_SQL`) and the tables of the sign-in requests (`hermet::SIGN_IN_TABLES_SQL`) |
| `tests/local.py` | The whole flow on `hermet dev`, reading each code from the email that is kept as a file |
| `src/components/next_field.html` | The hidden field `next` of the sign-in form: the browser fills it from the query (`?next=`), and the page shown again (422) has the value the form sent |
| `tests/next.cjs` | In Chromium (Playwright): a guest sent here from a members-only page is back on that page after signing in |

## What happens

The sign-in flow is a set of routes in the manifest: the two pages the site gives (`GET /signin`, `GET /signin/code`)
and the form behind each (`POST` to the same path), which Hermet adds and runs. The site's code is the pages, the
email's text and `members::of`.

1. `POST /signin` with `email`. What was typed must have the shape of an address, or the sign-in page is shown again
   (422). For an address, Hermet stores a sign-in request in D1 and sends a code to the address, then sends the browser
   to `/signin/code` (303) with a cookie that holds the request's ID. It does the same for every address: the answer
   does not say whether the address is a member.
2. `POST /signin/code` with `code`. The right code ends the request. Only then is `members::of` asked who the address
   is; it makes the member when the address is new. A session starts, and the browser goes to `/account` (or to the
   `next` the first form named). A wrong code shows the page again (422).

```rust
.sign_in(
    EmailSignIn::new(DB, MAIL)
        .secret("SIGN_IN_KEY")
        .from_var("SIGN_IN_FROM")
        .ask(Page::at("/signin", pages::signin::load).until_deploy(), pages::signin::refused)
        .code(Page::at("/signin/code", pages::code::load).until_deploy(), pages::code::refused)
        .message(members::message)
        .member(members::of)
        .then("/account")
        .limit(Limit::brake(BRAKE).per_client()),
)
```

What holds:

- A code is used once and for 10 minutes.
- One request takes five answers. Wrong codes are also counted for the address and for the client, ten in each hour
  of the clock. Past any of the three the code is gone, and the visitor asks for a new one.
- At most five codes are sent to one address in each hour. The sixth request gets 429 with `Retry-After`.
- The database holds an HMAC of the code under the secret `SIGN_IN_KEY`, not the code. The secret is not in the
  database, so the database alone cannot be used to sign in.
- Both forms have the brake at their entrance: one client that floods them gets 429 before the body is read.

Someone who knows a member's address can use up that address's five codes of the hour, and the member then waits for
the next hour to sign in. The brake slows this down for one client; it does not stop it.

## Run it locally

```sh
hermet dev --mode local
```

`hermet dev` sends nothing. Each email is logged and kept as a JSON file under `.hermet/dev/local/mail/MAIL/`: the code
is in its `text`. The local mode writes its key in `cloudflare.rs`, since it protects nothing there.

```sh
HERMET_MODE=local cargo test --locked -p hermet-sign-in   # the email's text, the migrations (2 tests)
hermet build --mode local
sh ../../scripts/with-hermet-dev.sh 8801 / local sh -c 'python3 tests/local.py && node tests/next.cjs http://127.0.0.1:8801'   # next.cjs needs Playwright
```

## Deploy it

Sending to any address needs the Workers Paid plan: Cloudflare's Email Sending, which is in beta. On the free plan a
Worker sends only to the account's verified destination addresses, which is not enough for members.

At Cloudflare (dashboard, Email Service): onboard the sender's domain for Email Sending. Create a D1 database and a KV
namespace. Then, with the three variables set (every `hermet` command reads `cloudflare.rs`, which needs them), apply
the migrations, deploy, and set the secret:

```sh
export SIGN_IN_FROM=signin@your-domain.example   # an address on the domain set up for sending
export SIGN_IN_DB_ID=…                           # the ID of the D1 database
export SIGN_IN_SESSIONS_ID=…                     # the ID of the KV namespace
hermet d1 migrate DB
hermet deploy
openssl rand -base64 32 | tr -d '\n' | hermet secret put SIGN_IN_KEY
```

Until the secret is set, both forms answer 500. Changing it later ends the sign-in requests that are open.
