## Chapter 17 review — How far did we follow one message?

Hinata submitted “What time does the reading group start?”, reached `/thanks`, and produced a local notification JSON file. Because the file records `"sent": false`, no real email left our fictional front desk. Below is a summary of the notification flow, rate limiting, and troubleshooting rules built in this chapter.

### Branching and troubleshooting for POST /contact

In the finished `notice` project, `POST /contact` ends in one of four outcomes. Use the HTTP status code to decide where to investigate first:

| What happened locally | POST response | New notification records | Where to check first |
|---|---|---|---|
| A field was missing or over its character limit | 422 | None | The fields and instructions that came back |
| We put a recipient we hadn’t allowed on a notification | 500 | None | The “Could not request notification” line in the terminal and how the recipient in the program matches the configuration |
| We went over the count set at the entrance | 429 | None | The `over the limit of BRAKE` line in the terminal, which entrance we counted at, when we started, and how many we counted |
| We accepted the form and directed the browser to the thank-you page | 303 | One | The filename in the terminal and the contents of that message |

Key operational takeaways:

- **Diagnose `500` from the server log**: Failing at `deps.email(...)?` also returns `500`, so never assume an address mismatch from the browser alone—inspect the text after `Could not request notification` in the server log.
- **Separate user messages from server records**: Only `422` shows actionable details on the user’s screen; for `500`, `429`, and `303`, the browser gets a brief status while the store inspects logs and records.
- **Keep test data fictional**: Use only fictional names and messages in local files and shared screens.

### Check your understanding

1. Since the name field contains “Hinata,” can we set the email’s sender (`From`) to Hinata?
2. We wrote the owner’s address in both `cloudflare.rs` and `contact.rs`. What role does each play?
3. The browser showed “Form accepted” and the local file contained `"sent": false`. Did the exercise fail?
4. Within the same minute, you submit one blank form, then one valid form, reload `/thanks` twice, and submit another valid form. How many new notification files are created locally?
5. We verified a limit of 2 requests per minute locally. Can we use this configuration as-is to cap reading-group reservations at the first 2 people from anywhere?

### Answers and explanations

1. No. The form collects only a name string with no contact address or identity verification. Use the store’s front-desk address as `From` and place the submitted name in the body.
2. `cloudflare.rs` restricts which destination addresses the binding allows; `contact.rs` specifies the recipient of each email. A mismatch is rejected even locally, returning `500` and logging the reason after `Could not request notification`.
3. No—that is the intended behavior. `hermet dev` captures each message in a local JSON file instead of sending real email. Real sending-domain setup, destination verification, and inbox delivery were not tested.
4. One. The blank submission (`422`) uses the first count, the valid submission (`303`) uses the second and writes one file, reloading `/thanks` (`GET`) affects neither count nor files, and the final POST is rejected with `429`.
5. No. Entrance request counts differ from confirmed bookings, production Cloudflare Rate Limiting counts approximately per data center, and counts reset when the time window rolls over. Enforcing seat limits requires atomic checks and writes in a database, such as Hermet’s `Limit::exact`.

### Key terms

| First seen | Term | What to remember |
|---|---|---|
| 17-1 | Email notification | An email sent automatically to a fixed recipient when an event such as form acceptance occurs |
| 17-2 | Binding | Configuration linking an external capability to a Worker under a callable name |
| 17-2 | Cloudflare Email Service | Cloudflare’s service for sending and receiving email |
| 17-3 | Constant | A named value that never changes at runtime (declared with `const`) |
| 17-3 | `Email` (type) | Type representing an email-sending binding name |
| 17-3 | `.destination_address()` | Restricts email delivery to a single recipient address |
| 17-3 | `.allowed_sender_addresses()` | Specifies allowed sender addresses as an array |
| 17-3 | `.env()` | Method that attaches a named binding to a Worker |
| 17-3 | `hermet::bindings!` | Macro that exposes configured bindings as typed constants in Rust |
| 17-4 | `SendEmailBuilder` | Builder that constructs an email from sender, recipient, subject, and body |
| 17-4 | `send_with_builder` | Method that submits a built email for delivery |
| 17-4 | `if let` | Executes a block only when a value matches a single pattern |
| 17-4 | `Reject::Internal` | Hermet error value that returns `500` to the browser and logs the detail only on the server |
| 17-4 | 503 | Status code indicating temporary overload or maintenance |
| 17-5 | Email Sending | Programmatic email-sending feature of Cloudflare Email Service |
| 17-5 | Sending domain | Domain configured in DNS for the part to the right of `@` in the sender address |
| 17-5 | Verified destination address | Recipient address registered on a Cloudflare account and confirmed via verification email |
| 17-7 | Rate limiting | Capping the number of requests accepted within a given time window |
| 17-7 | Rate Limiting | Cloudflare feature that counts calls in a period and signals whether a Worker should proceed |
| 17-7 | `RateLimit` (type) | Type representing a Rate Limiting binding name |
| 17-7 | Namespace | Identifier (`.namespace()`) separating or sharing Rate Limiting count groups |
| 17-7 | `.per_route()` | Aggregates request counts across an entire route |
| 17-7 | 429 | Status code indicating too many requests (`Too Many Requests`) |

### On to the next chapter

The `BRAKE` counter lives in memory (`in memory`) and disappears when the server stops, while local notification JSON files exist only in `hermet dev` and are not created in production.

Likewise, book data so far has required editing source code and rebuilding the site. In the next chapter, we introduce databases (Cloudflare D1) to persist and query data across restarts and deployments.

Next up — Chapter 18 — Database basics
