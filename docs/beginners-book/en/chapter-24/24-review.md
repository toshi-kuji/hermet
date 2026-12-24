## Chapter 24 review — Back in the same seat

Hidamari Books’ `/name` page now displays “Hello, Tanaka.” even when reopened from a bookmark, while keeping Suzuki’s session in another browser completely isolated.

### End-to-end flow: session creation, display, and logout

The full lifecycle from selecting a name to personalized rendering and logout runs as follows:

1. `remember` receives `POST /name` and validates that the submitted value is `"Tanaka"` or `"Suzuki"`.
2. `ctx.sessions().start` stores a new session in KV (`SESSIONS`) with the chosen name in `User.id`. After saving it, the method ends any previous session identified by the request cookie and returns the new cookie.
3. The server returns a `303` redirect with `Location: /name` and `Set-Cookie` (`__Host-hermet-session`, `Max-Age=86400`).
4. The browser sends `GET /name` with the `Cookie` header attached.
5. Gate validates the session, and the `greet` Server Island reads `record.user.id` from `ctx.session()` (`Option<&Session>`) and renders the greeting.

Reopening from a bookmark starts at Step 4. Clicking “Log out” sends `POST /logout` (`forget`), which calls `ctx.sessions().end()` and returns `Set-Cookie` with `Max-Age=0`, returning Step 4 to “You haven’t chosen a name yet.”

### Implementation reference by feature

| Feature | File and function | Key APIs |
|---|---|---|
| Storage and expiration | `app` in `src/manifest.rs` | `Sessions::kv` and `ttl_days` inside `.sessions` |
| Starting a session | `remember` in `src/pages/name.rs` | `ctx.sessions().start` and `set_cookie` on the redirect |
| Personalized rendering | `greet` in `src/pages/name.rs` | Matching `ctx.session()` (`Some` / `None`) |
| Ending a session | `forget` in `src/pages/name.rs` | `ctx.sessions().end` and `set_cookie` on the redirect |

The first row is startup configuration; the remaining three run per request. `greet` only reads session state without writing.

### Check your understanding

1. After clicking “Try Tanaka” in browser A, you share only the URL with a separate browser B. Does browser B also display Tanaka?
2. What problem occurs if you move the greeting from a Server Island into `NamePage.title`?
3. After logging out in browser A, another open tab in A still shows “Hello, Tanaka.” What should you do first to verify logout succeeded?
4. How can you verify that Suzuki’s session in browser B remained active after browser A logged out?
5. Is it safe to display Tanaka’s private inquiry history only to visitors who clicked “Try Tanaka”?

### Answers and explanations

1. No—browser B displays “You haven’t chosen a name yet.” Even with the identical URL, browser A’s cookie is not part of the URL.
2. `NamePage` is cached as shared HTML (`.until_deploy()`) and reused across visitors, risking leaking Tanaka’s name to other users. Per-user content must stay inside the Server Island (`greet`).
3. Reload that other tab. It is still showing HTML rendered before logout; reloading sends a fresh request and confirms the server returns “You haven’t chosen a name yet.”
4. Reload `/name` in browser B and verify that a fresh response returns “Hello, Suzuki.” A and B hold independent sessions, so logging out in A does not affect B.
5. No. Anyone can click “Try Tanaka,” so it provides no identity verification (authentication). Gating on the practice `DEMO` role has the same flaw; never expose private data behind it.

### Key terms

| First seen | Term | Summary |
|---|---|---|
| 24-1 | Stateless | Property of HTTP where each request is handled independently without retaining prior exchanges |
| 24-2 | Cookie | Small name-value pair stored by the browser per site and attached automatically to matching requests |
| 24-2 | `Set-Cookie` | Response header instructing the browser to save, update, or delete a cookie |
| 24-2 | `__Host-` | Cookie name prefix enforcing `Secure`, `Path=/`, and no `Domain`, preventing cross-host reads or overwrites |
| 24-2 | `localhost` | Hostname pointing to the local machine (treated as a distinct host from `127.0.0.1` for cookies) |
| 24-3 | Session ID | Hard-to-guess value uniquely identifying one session from all others |
| 24-3 | `Member` | Hermet type representing a membership category |
| 24-3 | `!=` | Inequality operator returning `true` when two values differ |
| 24-3 | `&&` | Short-circuiting logical AND operator returning `true` only when both conditions hold |
| 24-3 | `User` | Hermet type holding the site’s user identifier |
| 24-3 | `.sessions()` | Method on `context::Form` returning the session manager for the current request |
| 24-3 | `.start()` | Method that saves a new session, ends the previous session if present, and returns the new cookie |
| 24-3 | `.set_cookie()` | Method attaching a `Set-Cookie` header to a redirect response |
| 24-4 | `.sessions()` on `App` | Method registering site-wide session configuration |
| 24-4 | `Sessions::kv` | Function building session configuration backed by a KV binding |
| 24-4 | `.ttl_days()` | Method setting session lifetime in days from creation |
| 24-4 | `.members()` | Method listing membership categories allowed in sessions |
| 24-4 | `Max-Age` | Cookie attribute specifying maximum lifetime in seconds (`0` deletes the cookie) |
| 24-6 | Logging out | Explicitly ending the active session and discarding its cookie |
| 24-6 | `.end()` | Method that invalidates the current session and returns a cookie-clearing instruction |
| 24-7 | Profile | Browser boundary isolating settings and cookie storage |

### On to the next chapter

This chapter connected repeat visits within a single browser using sessions. Supporting cross-device continuity and protecting private data requires verifying user identity (authentication). In the next chapter, we implement email verification.

Next up — Chapter 25 — Verifying identity by email
