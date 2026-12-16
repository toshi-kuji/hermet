## Chapter 37 review — Make it possible to check the same things tomorrow

Starting from Aki’s question—“Will two-digit member numbers still display properly?”—this chapter built a layered verification workflow: Rust unit tests for display-name formatting, `hermet check --full` for `wasm32` compilation and template checks, a Node.js HTTP response script, and Playwright end-to-end tests covering concurrent sessions and cache reuse, along with reproducible local-vs.-production test records.

### Test artifacts created

| File | What it verifies |
|---|---|
| `testshop/src/members.rs` | Whether member ID `12` produces the expected display name (unit test) |
| `testshop/src/pages/account.rs` and `account/who.html` | Matching fields between `Who` and the template (`hermet check --full`) |
| `visit/first.mjs` | `302` status and `Location` header for signed-out `GET /account` |
| `visit/form.mjs` | Submitting the `/login` form and navigating to `/login/code` |
| `visit/readers.mjs` | Two signed-in users alternating on `/account` plus a signed-out redirect (manual six-digit entry) |
| `visit/auto.mjs` | Unattended version of `readers.mjs` reading six-digit codes from local email JSON files |
| `visit/dictionary.mjs` | Chapter 36 dictionary counts (“切り口” → 3, “棚” → 1) |

Both the Chapter 36 dictionary counts and the six-digit login verification are now repeatable automated checks.

### Check your understanding

1. `cargo test` ends with `0 failed`. What else must you check before concluding your target test passed?
2. If you accidentally append an extra period to the display name, can you ship as soon as `hermet check --full --mode local` passes?
3. A signed-out user opens `/account` and sees `200` in developer tools. What do you inspect to determine whether member data leaked?
4. In `readers.mjs`, why check that the other user’s name is absent after already confirming your own name is present?
5. Both users saw their own names, but `x-hermet-renderer-cache: HIT` never appeared. What remains unverified?
6. Only a note saying “Tried signing in by email” remains. What should you add for a local test record?
7. Why should you still run `hermet check --full --mode local` even when `HERMET_MODE=local cargo test` reports `3 passed`?
8. `hermet dev --mode local --no-build --port 8837` fails with `Failed: port 8837 on 127.0.0.1 is in use`. Will switching to `--port 8838` always fix it?

### Answers and explanations

1. Check the run count and the specific test line (`members::keeps_the_whole_number ... ok`). A mistyped filter can run `0 tests` and still report `0 failed`.
2. No. `hermet check --full` only validates syntax and types (`String`). String-content requirements must be verified with `cargo test` or rendered HTML checks.
3. Check which URL returned `200`. While signed out, `GET /account` returns `302` (`Location: /login?next=/account`), and `GET /login?next=/account` returns `200` with the sign-in page.
4. Checking only for your own name passes even if the other user’s name also appears on the page. Explicitly asserting the absence of the other user’s name and address across the entire HTML prevents mixed output.
5. You have not verified that personal data stays isolated when the shared HTML shell is reused from cache; rebuilding from scratch every time tests a different condition.
6. Record that fictional addresses were used, six-digit codes were read from local `hermet dev` files, and real email delivery was not tested (omit the codes themselves and cookies).
7. `cargo test` compiles for the host OS and skips `#[cfg(target_arch = "wasm32")]` functions (`of`, `logout`). `hermet check --full --mode local` runs `cargo check` for `wasm32` to catch type errors there.
8. First check what holds port `8837`. If an existing `hermet dev` for `testshop` is running, changing ports still fails with `Failed: a hermet dev is already running for mode local here`. Stop the existing process with `Ctrl + C` and restart on `8837`.

### Key terms

| First seen | Term | Summary |
|---|---|---|
| 37-1 | Test | Setting up conditions and verifying actual results against expectations |
| 37-1 | Unit test | Testing a small unit such as a single function in isolation |
| 37-1 | `#[test]` | Rust attribute registering a function as a test case |
| 37-1 | `assert_eq!` | Macro comparing two values for equality and failing on mismatch |
| 37-1 | Expected value | The specification-defined answer written in advance |
| 37-1 | `Cargo.lock` | Lockfile pinning exact versions of dependency crates |
| 37-2 | `cargo test` | Command that discovers, runs, and reports Rust tests |
| 37-2 | `HERMET_MODE` | Environment variable specifying the Hermet configuration mode |
| 37-2 | `--lib` | Option restricting `cargo test` to library crate unit tests |
| 37-2 | Regression test | Re-running checks to verify prior functionality remains intact after changes |
| 37-3 | `cargo check` | Command verifying Rust compilation and types without emitting binaries |
| 37-3 | Debugging | Isolating a defect’s root cause, fixing it, and verifying the fix |
| 37-4 | Chromium | Open-source browser engine underlying Chrome |
| 37-5 | Node.js | Runtime for executing JavaScript outside the browser |
| 37-5 | npm | Package manager for Node.js |
| 37-5 | `redirect: "manual"` | Node.js `fetch` option returning redirect responses without following them |
| 37-5 | `assert.equal` | Strict equality assertion in Node.js (`node:assert/strict`) checking type and value |
| 37-6 | Playwright | Automation library for driving real browsers from code |
| 37-6 | `getByLabel` | Playwright locator selecting an input by its associated label text |
| 37-6 | `getByRole` | Playwright locator selecting an element by accessibility role and name |
| 37-6 | `waitForURL` | Playwright method waiting until the page navigates to a target URL |
| 37-7 | `readFileSync` | Node.js function reading file contents synchronously |

### On to the next chapter

Hidamari Books now wants to restrict tomorrow’s reading group to the six members who signed up. Being a signed-in member is no longer the same as being authorized for that meeting. The next chapter examines authentication vs. authorization, input/output boundaries, HTTPS/TLS, CSP, CSRF, and secrets management.

Next up — Chapter 38 — Security basics
