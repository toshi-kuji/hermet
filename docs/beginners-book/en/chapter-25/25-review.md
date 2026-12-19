## Chapter 25 review — Three emails and one member

“Three whole emails and just one member?”
Owner Aki is looking at the three email files stored in the local folder: the first succeeded after one typo, the second signed back in after sign-out, and the third expired after 10 minutes. Although all three went to `tanaka@hidamari.example`, `members` holds just one row and both sign-ins used the same member ID (`Hidamari Member #1`).

### Mapping questions to where we inspect state

| Question | Where to check |
| --- | --- |
| What email wording and six-digit code were generated? | `text` in the JSON file under the local `MAIL` folder |
| Is a sign-in request still valid (time and attempts)? | The browser’s `__Host-hermet-login` cookie and expiration/attempt counts in D1 `hermet_logins` |
| Is this a returning or first-time member? | The `id` of the row matching `address` in `members` |
| What display name and address appear on this visit? | `display_name` and `ADDRESS` read from the session by `who` |

- Unlike the Chapter 24 buttons, the server now verifies a one-time code before resolving a member ID and issuing a session.
- Because members are looked up by email address in `members`, the same member ID works across different browsers and devices.
- This chapter ran entirely locally; real email deliverability, inbox exclusivity, and per-IP rate limiting in production (locally all tabs share one counter) require separate verification.

### Check your understanding

1. Why did `members` still have `0` rows after the first email file was created?
2. When `POST /login/code` returns `422`, will retyping the six digits from the same email always succeed?
3. After signing out following the first sign-in, why did signing in with the second email produce the same member number even though the previous session had ended?
4. While an expired sign-in request still has `1` row in `hermet_logins`, can a user sign in by submitting the matching six digits?
5. After running `hermet dev cron` past expiration, which records were deleted and which remained?
6. Once Tanaka (Hidamari Member #1) completes email authentication, what determines whether Tanaka can view Suzuki’s hold list?

### Answers and explanations

1. Requesting a code only creates the sign-in request rows (`hermet_logins` / `hermet_login_answers`) and the email. `members::of`, which inserts or fetches a member row, runs only after code verification succeeds.
2. Not always. Both a retryable typo (`wrong.html`) and a terminal failure—expired, already used, or 5-attempt limit reached (`gone.html`)—return `422`. In the terminal case, the user must request a new code.
3. Signing out ends only the KV session; the `members` row in D1 persists. On re-login, matching `address` returns the existing `id` and starts a new session for that member.
4. No. The browser discards `__Host-hermet-login` after 10 minutes (`Max-Age=600`), and even if a client keeps sending the cookie, the server’s D1 expiration check rejects it. Expiration enforcement is independent of row cleanup.
5. Only the expired `hermet_logins` and `hermet_login_answers` rows were deleted. The `members` row and the local mail files under `.hermet/dev/local/mail/MAIL/` remain untouched.
6. **Authorization**, which is separate from authentication. Under a “your own holds only” rule, authenticating as Tanaka still does not grant permission to view records tied to Suzuki’s member ID.

### Key terms

| First seen | Term | Summary |
| --- | --- | --- |
| 25-1 | Authentication | Verifying which user a request belongs to using a clue tied to that person |
| 25-1 | Authorization | Deciding whether an authenticated user is allowed to view a resource or perform an action |
| 25-2 | One-time code | Short sequence of digits/characters valid for a single verification and invalidated on use or expiry |
| 25-2 | Workspace | Cargo feature for sharing dependencies and build settings across multiple projects |
| 25-2 | `[profile.release]` | Release-build optimization settings (3 lines minimizing Wasm size) |
| 25-3 | `EmailLogin` | Configuration type for email one-time code verification and session creation |
| 25-3 | `.email_login()` | Registers email-login pages and forms (`GET`/`POST`) together on the app |
| 25-3 | `.ask()` / `.code()` | Configures the email input page, code verification page, and each refusal handler |
| 25-3 | `.message()` / `.member()` | Specifies the email-builder callback and the post-verification member-resolution callback |
| 25-3 | `.from_var()` | Names the environment variable holding the sender address |
| 25-3 | `.secret()` | Names the environment variable holding the secret key for code verification |
| 25-4 | `LoggedIn` | Return type providing user ID, role, and session values to Hermet upon sign-in |
| 25-4 | `LoggedIn::value()` | Stores a key-value pair in the session being started |
| 25-4 | `.as_ref()` | Borrows the inner value of an `Option` without moving ownership |
| 25-4 | `.and_then()` | Runs a closure only on `Some` and returns the resulting `Option` |
| 25-4 | `Session::value()` | Looks up a stored session value by key, returning an `Option` |
| 25-4 | `.unwrap_or_default()` | Returns the type’s default value when an `Option` is `None` |
| 25-6 | `UNIQUE` | SQL constraint preventing duplicate values in a column |
| 25-6 | `DO UPDATE` | SQL `ON CONFLICT` clause that updates the conflicting row |
| 25-6 | `excluded` | Identifier referencing the candidate row that conflicted during `ON CONFLICT` |
| 25-6 | `.then()` | Sets the default redirect destination after successful sign-in |
| 25-7 | `.per_client()` | Counts by user ID when signed in and by source IP when signed out (shared counter in local `hermet dev`) |
| 25-7 | `.minutes()` | Sets one-time code lifetime in minutes (1–60; default 10) |

Key commands used in this chapter: `cp -R` for recursive copy (25-2), `ls -t` for newest-first listing (25-4), and `hermet dev cron` for manually triggering scheduled cleanup (25-7, 25-8).

### Save the starting point for Chapters 31 and 40

Later exercises need the sign-in site exactly as it is now. Stop the local server and run these commands from `bookshop/signin` if you don’t already have the book’s `samples/chapter-25/signin` folder. Copy only the listed files. The local database, email and secrets stay behind.

```sh
mkdir -p ../samples/chapter-25/signin
cp -R Cargo.toml Cargo.lock LICENSE build.rs cloudflare.rs db public src ../samples/chapter-25/signin/
```

In the **copy**, change all three `../hermet/crates/` paths in `Cargo.toml` to `../../../hermet/crates/`. Create a `.gitignore` in that copy with one entry per line for `target/`, `build/`, `.hermet/`, and `.dev.vars`. The original `bookshop/signin` stays where it is for Chapter 26.

### On to the next chapter

So far, we always entered through `/login` before reaching `/account`. In Chapter 26, we continue with the signed-out `signin` project and implement access control (authorization, redirects, and role restrictions) when someone opens members-only pages directly.

Next up — Chapter 26 — Building a members-only page
