## Chapter 24 review — Back in the same seat

### Follow one little greeting

“Hello, Tanaka.”

Once when you pressed “Try Tanaka,” then again when you came back to the bookstore from a bookmark. This time, let’s follow the whole sequence that gave you the same sentence both times.

1. `remember` gets `POST /name` and checks whether what came in is “Tanaka” or “Suzuki.”
2. We make a new session with `start`. If the browser still has a previous session, we end it first. The chosen name goes into the record for this session as the `id` of our practice `User`.
3. In the `303` response we hand over the next destination and the cookie we’d like the browser to save.
4. The browser sends `GET /name`. If there’s a cookie that meets the conditions, it attaches it.
5. The Gate looks up the record for this session. If `greet` gets a usable session, it makes a greeting with that person’s name in it.

When you reopen the page from a bookmark, start at 4. Finally, when you press “Sign out,” we end the current session with `POST /logout` and, on success, ask the browser to let go of the cookie too. Go back to 4 from there and the greeting is “You haven’t chosen a name yet.”

### Where to look from setup to sign-out

| What you want to know | File and function | What to look for |
|---|---|---|
| Storage and expiration | `app` in `src/manifest.rs` | `Sessions::kv` and `ttl_days` inside `.sessions` |
| Make one session | `remember` in `src/pages/name.rs` | `deps.sessions().start` and `set_cookie` on the response |
| Choose the greeting | `greet` in the same file | Whether `Option<Session>` is `Some` or `None` |
| End this session | `forget` in the same file | `deps.sessions().end` and `set_cookie` on the response |

Only the first row is something the bookstore can decide before a single customer arrives. In the other three rows, the functions that get each incoming request go to work. When we choose a greeting, there’s no line that saves the name we got all over again.

### Check your understanding

1. We pressed “Try Tanaka” in A. If we pass just the page’s URL to B, will B see Tanaka too? B is a separate browser opening this bookstore for the first time.
2. Someone suggests moving the greeting from a Server Island to the `title` of `NamePage`. What part of the bookstore’s design would we lose?
3. We signed out in A. We can see Tanaka in A’s other tab. To decide whether signing out worked, what would you try first in that tab?
4. We haven’t asked Suzuki in B to press Sign out. What would you do and what would you need to see to tell that B can carry on after A signs out?
5. Someone wants to put a copy of a question Tanaka sent us on the greeting page under “Your question.” Would it be OK if we showed it only to someone who pressed “Try Tanaka”?

### Answers and explanations

1. B sees “You haven’t chosen a name yet.” The same URL can open the same bookstore, but the cookie A received isn’t part of the URL.
2. We fill in the values in `NamePage` when we make the shared page, and we use that HTML again when someone else opens it. Put one person’s name in there and we could end up showing their greeting to another person. In `greet` we could take the session for that request and make just one line.
3. Reload the other tab too. A screen we’ve left open may keep showing the words we got before signing out. Check whether the bookstore answers the next request with “You haven’t chosen a name yet.”
4. Open `/name` afresh in B and check that you get back “Hello, Suzuki.” A and B each had a separate session, and what we ended in A was one of those two.
5. Keep it private. We designed this button so anyone who presses it can play Tanaka. Being able to press “Try Tanaka” tells us nothing about whether they’re the Tanaka who wrote the question. That’s why in 24-1 we decided to show someone who pressed the button only the name that’s already on it. Making the practice category `DEMO` a condition leaves us in the same situation.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 24-1 | Stateless | HTTP treats each request independently without assuming it knows the previous exchange |
| 24-2 | Cookie | Small value the browser remembers with a name for a site and attaches to requests that meet the conditions |
| 24-2 | `Set-Cookie` | Response header that asks the browser to save or update a cookie |
| 24-2 | `__Host-` | Mark on a cookie name that gets the browser to ensure it goes only to the host it came from and other hosts can’t overwrite it |
| 24-2 | `localhost` | Hostname pointing to the computer you’re using |
| 24-3 | Session ID | Value that tells one session apart from the others |
| 24-3 | `Member` | Hermet type that says which membership category to use |
| 24-3 | `!=` | Gives true when the values on the left and right are unequal |
| 24-3 | `&&` | Checks the right condition only when the left holds and gives true when both hold |
| 24-3 | `User` | Hermet type holding the ID the site uses to tell users apart |
| 24-3 | `.sessions()` | Method that gets the tools for working with this request’s session from `Deps` |
| 24-3 | `.start()` | Method that makes a new session record and returns a cookie on success. Ends the browser’s previous session first |
| 24-3 | `.set_cookie()` | Method that adds instructions to the response to pass a cookie to the browser |
| 24-4 | `.sessions()` on `App` | Method that registers session settings for the site |
| 24-4 | `Sessions::kv` | Function that builds session settings by choosing which KV store to use |
| 24-4 | `.ttl_days()` | Method that sets how many days a session can be used from the time it starts |
| 24-4 | `.members()` | Method that lists the membership categories allowed in sessions |
| 24-4 | `Max-Age` | Sets how many seconds at most to keep a cookie from the time it arrives |
| 24-6 | Signing out | Ending the current session so nobody gets treated as continuing it |
| 24-6 | `.end()` | Method that ends the session for this request and, on success, returns a value to use in instructions to delete the cookie |
| 24-7 | Profile | Separate space a browser uses to keep one person’s settings, cookies, and so on together |

### On to the next chapter

The bookstore we have now can handle a return visit in the same browser from someone who said “Tanaka” at the start. To look after a treasured book for them, we’d like to check one more thing right where they first tell us who they are. Once we can do that, we’ll also have a way to welcome someone coming in from another browser or another machine as the same member.

Next we’ll practice making a short message from the bookstore that only someone who received it can answer.

Next up — Chapter 25 — Verifying identity by email
