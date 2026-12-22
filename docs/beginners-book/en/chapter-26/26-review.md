## Chapter 26 review — A day that started with a bookmark

When signed-out Tanaka opened their `/account` bookmark, the server redirected them to `/login?next=/account` even though Tanaka’s row remained in `members`.
After Suzuki registered as a second member, both users opened `/club` and received the same shared meeting time (`x-hermet-shared-renderer-cache: HIT`) paired with their own display name and email address without mixing.
Access to members-only pages depends on the current request’s session and Gate authorization rules—not on table row counts or which link a visitor clicked.

### Four-point diagnostic reference

| What to check | Where to look |
| --- | --- |
| Which user ID and role were assigned at sign-in | `User` and role constant returned by `of` in `src/members.rs` |
| Which roles may access a page or form | `.only_for([...])` and `.sessions(...).members([...])` in `src/manifest.rs` |
| Source of personal info rendered on screen | `session` passed to `who` in `src/pages/account.rs` |
| Whether the shared shell was served from cache | `x-hermet-shared-renderer-cache` in DevTools Network (browser `Cache-Control` is always `private, no-store`) |

When access is denied, check the short screen message and HTTP status code (`302`, `401`, `403`, or `500`) first to narrow down the cause.

### Check your understanding

1. Why can a registered member like Tanaka be treated as a guest? Has their row been deleted from `members`, or what else can cause it?
2. Even though `EmailLogin` specifies `.then("/account")`, why did signing in return us to `/club`?
3. If we change the reading group time to 4 p.m. for all members, do we also need to edit the `who` Server Island?
4. When we temporarily removed `.guest_redirect("/login")` and visited `/staff`, what determined whether the server returned `401` or `403`?
5. If you load a page as a regular member, sign out in another tab, and then click a members-only button left open on the first tab, where does the server check membership again?

### Answers and explanations

1. The `members` row is still intact. Any request without a valid session—after sign-out, session expiration, or from a different browser profile—is treated as a guest.
2. Because `next=/club` was passed when starting sign-in. Since `/login` is a cached `.until_deploy()` shell, `x-next-field` in the browser read `/club` from the URL query string into a hidden input and submitted it to be stored in `hermet_logins.next`.
3. No—only `src/pages/account.html` needs editing, and `who` stays unchanged (in production, `.until_deploy()` rebuilds the shared shell on the next deploy). If you later move the time into D1 so Aki can edit it from an admin page, `.until_deploy()` loaders cannot read a database, so you would switch cache strategy as covered in Chapter 10.
4. Whether the request carried a valid authenticated session. Unauthenticated guests received `401` (or `302` with `.guest_redirect`), while authenticated users whose role was not in `.only_for([STAFF])` received `403`. Removing `.guest_redirect` changed only the guest response.
5. At the Gate in front of the form’s `POST` endpoint (`Form::at("/visit", members::visit).only_for([MEMBER])`). Seeing an old button in the browser never bypasses the `POST` authorization check.

### Key terms

| First seen | Term | Summary |
| --- | --- | --- |
| 26-1 | Guest | A visitor whose current request has no valid authenticated session |
| 26-2 | `.only_for()` | Method declaring the array of roles allowed to access a page or form |
| 26-3 | `next` | Query parameter and form field carrying the post-login return path |
| 26-3 | `type="hidden"` | HTML input type submitted with a form without being displayed on screen |
| 26-3 | `new` in JavaScript | Operator that creates a new instance of a specified type |
| 26-3 | `URLSearchParams` | Built-in browser API for parsing and reading URL query string parameters |
| 26-3 | `location.search` | Property returning the current URL’s query string, including the leading `?` |
| 26-3 | `URLSearchParams::get()` | Method returning the first value for a given query parameter name |
| 26-6 | `302` | HTTP status code indicating a temporary redirect to another URL |
| 26-6 | `.guest_redirect()` | Method specifying where to redirect guests who open a protected route |
| 26-6 | `401` | HTTP status code indicating missing or invalid authentication (`Unauthorized`) |
| 26-6 | `403` | HTTP status code indicating an authenticated user lacks permission or fails a check (`Forbidden`; first seen in Chapter 15) |
| 26-7 | `#[cfg(...)]` | Rust attribute that includes the annotated item only when a compile condition holds |
| 26-7 | `target_arch` | Configuration key naming the build target architecture (such as `wasm32`) |

### Cleaning up for the next chapter

In Chapter 27, we extend `bookshop/signin` with per-member favorite stars. To keep diffs clean, revert the four reading-group additions while the server is stopped (the finished Chapter 26 project is available in `samples/chapter-26/signin`, which uses Japanese for the notice and greeting):

- Remove the three-line “View the reading group notice” `<form>` from `src/pages/home.html`.
- Remove the `/club` and `/visit` route lines from `src/manifest.rs` (keep `/account` and `/logout`).
- Remove the `visit` function (including `#[cfg(target_arch = "wasm32")]` directly above it) from the end of `src/members.rs` (removing `/visit` first avoids compiler errors).
- Restore `src/pages/account.html` to `samples/chapter-25/signin/src/pages/account.html` (updating `lang`—already `"en"` here—`title`, `h1`, `h2`, and the paragraph under `h2`; keep the greeting in `who`).

Run `hermet check --full --mode local` in `signin` to confirm everything builds cleanly. Keep the `members` table and local data intact—Chapter 27 reuses both Tanaka’s and Suzuki’s rows.

### On to the next chapter

In this chapter we separated shared member information from per-user session data. Next, we let each member save and update their own persistent data (favorite stars) while isolating one member’s records from another’s.

Next up — Chapter 27 — Working with each member’s own data
