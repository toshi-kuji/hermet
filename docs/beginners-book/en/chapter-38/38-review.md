## Chapter 38 review — The seventh customer

### How far we checked the bookstore

All the seventh member did was choose a book they wanted to read. Suppose the connection to that person was protected and everything from sign-in to cookie handling worked just as we intended. We still wouldn’t know whether that member was one of tomorrow’s participants.

Carry the exchange safely, verify that this is a regular member, and allow that person to join tomorrow’s meeting. Having the first two jobs taken care of helped us think in concrete terms about where the last job was missing.

| What we want to check | Where to look again locally |
|---|---|
| Which words we’ll let through as a message | `share` in `src/meeting.rs` |
| Who to send to and in which room | `.only_for` in `src/manifest.rs` and `choose` in `src/meeting.rs` |
| Do we turn signed-out visitors away from both the page and the connection? | Steps 1 and 2 in 38-7 and whether we have `.only_for` in two places |
| Do we put the words on the screen as text? | `textContent` in `src/components/panel.html` |
| How much did we allow the browser to do? | The CSP on the page that actually arrived, including `script-src`, the two Trusted Types lines, and `frame-ancestors` |
| How many days do we keep treating requests as part of the same person’s visit? | `ttl_days` in `src/manifest.rs` and what happens after sign-out |
| What are we counting, and up to how many? | `BRAKE` in `cloudflare.rs`, where it’s used, and the rules for email sign-in |
| Where’s the secret value? | Where we use the name, the difference between local and production settings, and storing it with `hermet secret put` |
| Which names can people use to open the store? | `.domains`, `.workers_dev`, and `.preview_urls` in `cloudflare.rs`. Wrangler’s rules apply if there’s no setting |

We made this table for our local reading group. The files on our desk alone can’t tell us about the certificate for the name we’ll publish, email delivery, behavior across multiple locations, entrances to old versions, or handovers from one person to another. And every row in the table describes what we saw with the version of Hermet used in this book. That version of Hermet is an early prototype and hasn’t had an independent security audit. Only the newest version gets fixes.

### Check your understanding

1. The browser connected to the right bookstore over HTTPS. Do we now know that nobody mistyped the price we saw there?
2. We put messages that arrive on the list using `textContent`. Can we say from that alone that the conversation won’t reach anyone beyond the six?
3. The reading group’s JavaScript can’t directly read a cookie with `HttpOnly` set. Why could we still talk as members?
4. If we change the number for `BRAKE` to 6, can we limit tomorrow’s participants to the six who signed up?
5. Which do we leave in source code, the name for registering a secret value or the value itself? If we’ve already given out the value, why can’t we settle it just by fixing the source code?
6. All Suzuki could see on opening the account page was Suzuki’s own address. How would you go one step further to check that the store didn’t give out Tanaka’s details?
7. With `Limit::exact`, two people can’t take the last slot at once. So if we put `.limit(Limit::exact(DB, 6, Per::Day).per_route())` on the sign-up form, can we keep within the number of chairs?
8. What are we trying to prevent by issuing a fresh session ID at each sign-in?

### Answers and explanations

1. No. Even with the connection protected, if the price tag the store meant to send was wrong to begin with, it’ll arrive that way.
2. No. Putting the words on the screen as text happens after we receive them. The bookstore has to decide before that who may receive them.
3. The page’s JavaScript asked for a connection, and the browser included the cookie when the conditions were right. The Gate can check that session.
4. No. Counting requests at the entrance doesn’t check who signed up for which date. We need records pairing members with the meeting they’ll attend.
5. Write the name we’ll use. Store the value separately from the source code with `hermet secret put`. If you’ve already given the value out, it may still be in the recipient’s hands. Tell the person who can decide how to handle it, make the old value unusable, replace what’s needed, and check the effects.
6. On your own practice site, check whether the HTML Suzuki received includes Tanaka’s address. At the same time check that Tanaka’s HTML does have Tanaka’s address to help catch a mistake in how you’re checking. For anything delivered later in a separate exchange, look at that response too. Record which two people you tried and what you checked.
7. No. Here `Limit::exact` counts calls within one day starting at midnight UTC. It counts a second attempt by the same person too, doesn’t give a count back for a cancellation, and starts from zero again the next day. For chairs, we need sign-up records pairing meeting and member and a way to check for space and record one person in a single statement.
8. Session fixation, getting someone to keep using a session ID another person picked and planted ahead of time even after sign-in. Giving the user a fresh ID at sign-in makes the planted value useless.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 38-1 | Input boundary | Where we decide whether we can use something that came from outside for the store’s work |
| 38-1 | Output boundary | Where we decide who gets something we have on hand and in what form |
| 38-2 | Encryption | Changing contents so only someone with the necessary key can turn them back into the original and read them |
| 38-2 | TLS | A system that verifies the other party, encrypts the exchange, and checks for changes in transit |
| 38-2 | HTTPS | Protection for HTTP exchanges using TLS |
| 38-2 | Tamper detection | Finding changes to what was sent along the way |
| 38-2 | TLS handshake | An exchange at the start to verify the other party and agree on the methods and keys to protect the connection |
| 38-2 | Server certificate | An electronic certificate linking a host name to the key the other party uses for it |
| 38-2 | Certificate authority | An organization that issues certificates for information it has verified |
| 38-3 | Content-Security-Policy | Rules a site gives the browser about what it may load or run on a page, among other things (CSP). One per site in this version of Hermet |
| 38-3 | default-src | Basic loading rule used when there’s no directive for the type |
| 38-3 | 'none' | A setting that allows nothing and nobody |
| 38-3 | script-src | Where we specify which JavaScript may be used |
| 38-3 | SHA-256 | One way to calculate a hash value from original data |
| 38-3 | Trusted Types | A browser mechanism for keeping strings out of places like `innerHTML`. Requested with CSP’s `require-trusted-types-for` and `trusted-types` |
| 38-3 | connect-src | Decides where JavaScript on the page may fetch data from or connect to |
| 38-3 | 'self' | Generally means the same origin as the page |
| 38-3 | form-action | Decides where we may submit forms on the page |
| 38-3 | base-uri | Limits the use of `<base>`, which changes the starting point for resolving resource locations on the page |
| 38-3 | frame-ancestors | Decides whether another page may show this page in a frame (`iframe`) |
| 38-4 | HttpOnly | Keeps the page’s JavaScript from reading a cookie value directly |
| 38-4 | Secure | Generally limits sending a cookie to protected connections |
| 38-4 | Path | Range of paths eligible to receive a cookie |
| 38-4 | SameSite | Decides whether a cookie may go along when you come from another site, among other cases |
| 38-4 | Lax | A SameSite setting allowing cookies in cases such as opening a whole page with GET via an ordinary link from another site |
| 38-4 | Session fixation | Getting someone to keep using a session ID chosen in advance by someone else even after signing in |
| 38-6 | Secret | A confidential setting stored separately so the running program can receive it by name |
| 38-6 | hermet secret put | A command that receives a value from standard input and stores it as a Worker secret without displaying it |
| 38-6 | `.gitignore` | A file listing names to leave out of consideration for tracking among files Git doesn’t track yet |

### On to the next chapter

There was one more piece of paper left on the desk. This one is for customers to take home. We can’t put an address on it that only opens on our own computer or a signal only the reading group members understand.

What do we need to prepare so that someone visiting the store for the first time can follow that name and find their way to Hidamari Books?

Next up — Chapter 39 — Custom domains and SEO
