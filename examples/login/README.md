# examples/login

Logging in with a one-time code sent by email, through Cloudflare Email Service. The visitor gives an email address,
the site sends a code of six digits to it, and typing the code starts a session. No password is stored.

| File | What it is |
|---|---|
| `cloudflare.rs` | The binding that sends (`MAIL`: any recipient, the site's sender only), the D1 database (`DB`), the session store (`SESSIONS`), the brake at the forms' entrance (`BRAKE`, Rate Limiting), the sender's address, and a cron trigger (once an hour: the run that removes the login requests that expired). Two modes: `default` (deployed; reads the sender and the IDs from the environment) and `local` (a sender at `example.com`, local storage) |
| `src/manifest.rs` | The top page, the login flow (`.email_login(EmailLogin::new(DB, MAIL)…)`: its two pages and the form behind each), the page for members and the form that logs out |
| `src/members.rs` | The member type, the text of the email, and who an address is (`of`: the member row of the address, made the first time it logs in) |
| `src/pages/` | The views and their HTML. The two pages with a form are also the pages shown again when the input is not accepted |
| `db/migrations/DB/` | The members, the table of Hermet's exact limit (`hermet::LIMITS_TABLE_SQL`) and the tables of the login requests (`hermet::LOGIN_TABLES_SQL`) |
| `tests/local.py` | The whole flow on `hermet dev`, reading each code from the email that is kept as a file; then the scheduled run (`hermet dev cron`), which removes a request that expired and keeps one that is open |
| `src/components/next_field.html` | The hidden field `next` of the login form: the browser fills it from the query (`?next=`), and the page shown again (422) has the value the form sent |
| `tests/next.cjs` | In Chromium (Playwright): a guest sent here from a members-only page is back on that page after logging in |

## What happens

The login flow is a set of routes in the manifest: the two pages the site gives (`GET /login`, `GET /login/code`)
and the form behind each (`POST` to the same path), which Hermet adds and runs. The site's code is the pages, the
email's text and `members::of`.

1. `POST /login` with `email`. What was typed must have the shape of an address, or the login page is shown again
   (422). For an address, Hermet stores a login request in D1 and sends a code to the address, then sends the browser
   to `/login/code` (303) with a cookie that holds the request's ID. It does the same for every address: the answer
   does not say whether the address is a member.
2. `POST /login/code` with `code`. The right code ends the request. Only then is `members::of` asked who the address
   is; it makes the member when the address is new. A session starts, and the browser goes to `/account` (or to the
   `next` the first form named). A wrong code shows the page again (422). At the hourly client limit the browser shows only
   `Too Many Requests` (429 with `Retry-After`).

```rust
.email_login(
    EmailLogin::new(DB, MAIL)
        .secret("LOGIN_KEY")
        .from_var("LOGIN_FROM")
        .ask(Page::at("/login", pages::login::load).until_deploy(), pages::login::refused)
        .code(Page::at("/login/code", pages::code::load).until_deploy(), pages::code::refused)
        .message(members::message)
        .member(members::of)
        .then("/account")
        .send_limits(20, 30)
        .limit(Limit::brake(BRAKE).per_client())
        .limit(Limit::exact(DB, 30, Per::Hour).per_client()),
)
```

What holds:

- A code is used once and for 10 minutes.
- One request takes five answers. The fifth wrong answer removes the code. After ten wrong answers for an address
  in a clock hour, a further wrong answer removes the code it was typed for.
- After ten wrong answers from one client in a clock hour, the code form answers 429 with `Retry-After` before
  checking another code. This uses no try. People sharing an IP share this limit. After waiting, ask for a new
  code if yours has expired.
- The sample also allows 20 codes per address per UTC day and 30 requests for codes per source per clock hour. A source is an IPv4 address or IPv6 /64. Ten wrong answers for an address pause new sends for the rest of the hour. A code already delivered can still be used within the normal request and client limits. Someone who knows a member's address can use up its allowance. The member then has to wait for the next clock hour after too many wrong answers, or until 00:00 UTC after the daily limit, to request a new code.
- At most five codes are sent to one address in each hour. The sixth request gets 429 with `Retry-After`.
- The database holds an HMAC of the code under the secret `LOGIN_KEY`, not the code. The secret is not in the
  database, so the database alone cannot be used to log in.
- Before reading a form, the Gate applies a brake of about 30 requests per client per minute at each
  Cloudflare location. Then D1 allows 30 attempts per client per UTC clock hour on each form. A guest
  counts by connecting IP and a signed-in visitor by user ID. Attempts include invalid input.
  Changing the email address uses the same `POST /login` allowance. The separate `POST /login/code`
  allowance lets the visitor verify the last code received. Both limits return 429, and D1's refusal
  includes `Retry-After`.
- A request that expired is removed, with the address it was for, when the next code is asked for and at each
  scheduled run (`src/lib.rs`: `hermet::scheduled`; `cloudflare.rs`: once an hour). The site has no job of its own.

Someone who knows a member's address can use up that address's five codes of the hour, and the member then waits for
the next hour to log in. The brake slows this down for one client; it does not stop it.

## Run it locally

```sh
hermet dev --mode local
```

`hermet dev` sends nothing. Each email is logged and kept as a JSON file under `.hermet/dev/local/mail/MAIL/`: the code
is in its `text`. The local mode writes its key in `cloudflare.rs`, since it protects nothing there.

```sh
HERMET_MODE=local cargo test --locked -p hermet-login   # the email's text, the migrations (2 tests)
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
export LOGIN_FROM=login@your-domain.example   # an address on the domain set up for sending
export LOGIN_DB_ID=…                           # the ID of the D1 database
export LOGIN_SESSIONS_ID=…                     # the ID of the KV namespace
hermet d1 migrate DB
hermet deploy
openssl rand -base64 32 | tr -d '\n' | hermet secret put LOGIN_KEY
```

Until the secret is set, both forms answer 500. Changing it later ends the login requests that are open.

This sample sets `.preview_urls(false)` in `cloudflare.rs` so older Worker versions with earlier session keys
are unavailable through version preview URLs. After deploying, check for `preview URLs: disabled`.
The regular `workers.dev` URL stays available. Before enabling previews or rolling back, check which session
keys and storage those versions can use.
