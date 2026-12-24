## Chapter 38 review — The seventh customer

### Security checklist and local inspection points

All the unregistered seventh member did was log in normally and pick a book. Even when HTTPS/TLS and session handling work properly, authentication alone cannot enforce “only the six who signed up” without explicit authorization. The table below maps each security boundary reviewed in this chapter to its local inspection point:

| Security concern | Where to inspect locally |
|---|---|
| Allowed message inputs | `share` in `src/meeting.rs` |
| Authentication and room routing | `.only_for` in `src/manifest.rs` and `choose` in `src/meeting.rs` |
| Logged-out rejection on pages and WebSockets | 38-7 Steps 1–2 and both `.only_for` entries |
| Text-only rendering against XSS | `textContent` in `src/components/panel.html` |
| Browser execution, connection, and framing limits | Live CSP header (`script-src`, Trusted Types lines, `frame-ancestors`, etc.) |
| Session lifetime and post-logout behavior | `ttl_days` in `src/manifest.rs`, post-logout checks, closing tabs |
| Rate limits and issuance caps | `BRAKE` in `cloudflare.rs`, route bindings, `EmailLogin` D1 limits |
| Secrets management | Config names in code, local vs. prod separation, `hermet secret put` |
| Public URL surface | `.domains`, `.workers_dev`, `.preview_urls` in `cloudflare.rs` (Wrangler defaults if unset) |

This table reflects local checks on `bookshop/chat` only; production certificates, real email delivery, multi-region behavior, old version URLs, and operational handovers require separate verification. Additionally, this version of Hermet is under active development with no independent security audit, and fixes apply only to the latest tagged release.

### Check your understanding

1. The browser connected to the real store over HTTPS. Does that guarantee the displayed book price has no typo?
2. Incoming messages are rendered with `textContent`. Does that alone ensure messages reach only the six registered attendees?
3. JavaScript cannot read an `HttpOnly` session cookie directly. Why could a logged-in member still send reading-group messages?
4. Will changing `BRAKE` to `6` restrict tomorrow’s meeting to the six members who signed up?
5. Which belongs in source code—a secret’s name or its value? If a secret leaks, why is deleting it from source code not enough?
6. Suzuki’s `/account` page visibly displayed only Suzuki’s address. How do you verify one step further that Tanaka’s address was never sent?
7. `Limit::exact` prevents concurrent requests from exceeding a cap. Does `.limit(Limit::exact(DB, 6, Per::Day).per_route())` on the sign-up form enforce a six-seat capacity?
8. What attack does regenerating a fresh session ID on every login prevent?

### Answers and explanations

1. No. HTTPS/TLS protects data in transit; a price mistyped on the server is delivered accurately as mistyped.
2. No. `textContent` prevents XSS after delivery, whereas deciding who may receive messages is server-side authorization.
3. When JavaScript requests a connection, the browser attaches the session cookie automatically under matching conditions, and Gate validates that session.
4. No. Entrance rate limiting counts requests per time window and cannot check who registered for which meeting; a `(meeting, member)` registration table is required.
5. Keep only the name in source code and store the production value via `hermet secret put`. Once leaked, existing copies remain valid after deleting the line—report the leak, rotate the secret, and assess downstream impact.
6. Inspect the full HTML returned to Suzuki to confirm Tanaka’s address is absent, paired with confirming Tanaka’s address is present in Tanaka’s HTML (and inspect subsequent WebSocket messages separately).
7. No. `Limit::exact` counts calls per UTC day: duplicate sign-ups by the same member consume slots, cancellations cannot decrement the count, and the counter resets to zero the next day. Capacity requires a `(meeting, member)` database table with atomic check-and-insert.
8. **Session fixation**—preventing an attacker from planting a known session ID before login and hijacking the session afterward.

### Key terms

| First seen | Term | Summary |
|---|---|---|
| 38-1 | Input boundary | Where untrusted external data is validated before use |
| 38-1 | Output boundary | Where held data is filtered and formatted for specific recipients |
| 38-2 | Encryption | Transforming data so only holders of the required key can decrypt it |
| 38-2 | TLS | Protocol providing peer verification, encryption, and tamper detection |
| 38-2 | HTTPS | HTTP protected by TLS |
| 38-2 | Tamper detection | Detecting in-transit modification of transmitted data |
| 38-2 | TLS handshake | Initial exchange verifying server identity and negotiating session keys |
| 38-2 | Server certificate | Electronic certificate binding a host name to a public key |
| 38-2 | Certificate authority | Trusted entity that verifies identities and issues certificates |
| 38-3 | Content-Security-Policy | HTTP header declaring allowed resources, scripts, and targets (CSP); site-wide in this version of Hermet |
| 38-3 | `default-src` | Fallback CSP directive for resource types without a specific directive |
| 38-3 | `'none'` | CSP value denying all sources |
| 38-3 | `script-src` | CSP directive specifying executable JavaScript sources or hashes |
| 38-3 | SHA-256 | Cryptographic hash algorithm used to fingerprint script/style contents |
| 38-3 | Trusted Types | Browser mechanism blocking raw strings in sinks like `innerHTML` (`require-trusted-types-for`, `trusted-types`) |
| 38-3 | `connect-src` | CSP directive restricting JS `fetch` and WebSocket targets |
| 38-3 | `'self'` | CSP value matching the page’s own origin |
| 38-3 | `form-action` | CSP directive restricting form submission targets |
| 38-3 | `base-uri` | CSP directive restricting `<base>` URL rewriting |
| 38-3 | `frame-ancestors` | CSP directive controlling third-party `iframe` embedding |
| 38-4 | `HttpOnly` | Cookie attribute blocking direct JavaScript (`document.cookie`) access |
| 38-4 | `Secure` | Cookie attribute restricting transmission to encrypted connections |
| 38-4 | `Path` | URL path scope for sending a cookie |
| 38-4 | `SameSite` | Cookie attribute controlling cross-site transmission |
| 38-4 | `Lax` | `SameSite` mode sending cookies on top-level GET links while withholding them on cross-site POSTs |
| 38-4 | Session fixation | Attack forcing a victim to use an attacker-chosen session ID after login |
| 38-6 | Secret | Confidential setting stored separately from source code and injected at runtime |
| 38-6 | `hermet secret put` | Command storing a Cloudflare Workers secret from stdin without echoing it |
| 38-6 | `.gitignore` | Configuration file listing untracked files excluded from Git |

### On to the next chapter

With local testing and security reviews complete, the next chapter covers publishing Hidamari Books under a custom domain using DNS and `.domains(...)`, along with SEO fundamentals for search engines and social sharing.

Next up — Chapter 39 — Custom domains and SEO
