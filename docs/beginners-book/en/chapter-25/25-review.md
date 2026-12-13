## Chapter 25 review — Three emails and one member

“Three whole emails and just one member?”

Aki, the owner, is leaning over to look at the email files lined up on your computer. With the first, we managed to answer after one typo. The second was for the same person’s return visit. With the third, we didn’t get our answer in on time.

We answered the last message after ten minutes, so the store wouldn’t take the digits anymore. All three went to the same address for Tanaka, yet we got to open the page and read the greeting twice. Both times the member number was the same.

### Where to look depends on what you want to ask

| What we want to ask | Where we looked |
|---|---|
| What wording did the bookstore prepare? | `text` in the file left in our local `MAIL` |
| Can this request still take an answer? | The request cookie left in the browser and the expiration and counts in the bookstore’s request record |
| Is this the same member as before? | The number on the row tied to the address in `members` |
| How should we greet them on this visit? | The name and address `who` took from the session |

In the last chapter, all you had to do to play someone’s role was pick which button to press. In this chapter the bookstore checked the code, then decided for itself which member it was. Both end with a greeting for you in the browser. That’s a big difference you can’t see just by looking at the screen.

We look for the member row by address. So if you can give the six digits that arrived at the same address, the store can welcome you as a member with the same number from another browser or even another machine. Now we’ve connected the two visits we wondered about at the end of the last chapter.

And this time we took on both receiving the messages and running the bookstore on the same computer. We sent no email outside it. Even when we can check answers locally, we still need separate checks on whether real mail gets through, whether only the right person can use that address, and what help people will need when the site is running. With rate limits too, everyone shared one count locally. Counting works differently on a deployed site.

### Check your understanding

1. We could open the file for the first email and the member table was still empty. Why?
2. We got a `422`. Will opening the first file and retyping the right digits always let us go on?
3. After signing in with the first email, we signed out and came back in with the same address. Why did we get the same member number even though the previous session was gone?
4. We counted expired requests and found one row left. Until we clear that row away, can we sign in if the digits match?
5. Even after cleanup, we still had the local email files. Which records disappeared and which stayed?
6. Tanaka (Hidamari Member #1) has finished the email check. What do we check to decide whether we can show them Suzuki’s list of holds?

### Answers and explanations

1. When we received the address, what we prepared were the request and comparison records and the email. We call `members::of`, which looks for a member row and adds one if it’s missing, after we accept a correct answer.
2. Read the message to see whether you can retype the same digits or whether there’s no usable code left. Same `422`, but once the deadline passes you can’t try again on that request. Even before then, you get up to five answers per request. Get the fifth try wrong too and that request is finished. You’ll have to ask for a fresh email.
3. The member row stays put even when we sign out. When the address matched, the bookstore took the number from that row and used it in a new session.
4. No. The browser discards the request marker after ten minutes, so the marker doesn’t reach the bookstore. Even if it kept arriving, the bookstore checks the expiration on the record before comparing answers. Deciding when to delete expired rows is a separate job.
5. The expired request and the row for checking its answer disappeared. That cleanup covered neither the member row nor the local files.
6. Check whether that member has permission to read that list. With a rule of “Your own holds only,” we can’t show Tanaka Suzuki’s list even after we’ve authenticated Tanaka. Remember in 25-1 how we put the member number on the store’s copy of the slip.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 25-1 | Authentication | Checking which user to accept someone as, using a clue tied to that person |
| 25-1 | Authorization | Deciding what we can show someone and what actions we can let them take |
| 25-2 | One-time code | Short series of letters or digits used for one check and no longer valid once used |
| 25-2 | Workspace | Cargo’s way to let several projects share settings |
| 25-2 | `[profile.release]` | Settings for a release build. We put three lines here to make the Wasm small, just as in the sample |
| 25-3 | `EmailLogin` | Type for setting up the steps to check a code sent by email and start a session |
| 25-3 | `.email_login()` | Registers the pages and forms for signing in by email together |
| 25-3 | `.ask()` and `.code()` | Set up the pages for asking for an address and checking the digits, including what to show on each when we can’t accept the input |
| 25-3 | `.message()` and `.member()` | Choose how to make an email on request and how to decide which member it is after a correct answer |
| 25-3 | `.from_var()` | Gives the name of the setting we read the sender from |
| 25-3 | `.secret()` | Decides which name to use to read the secret for checking the code |
| 25-4 | `LoggedIn` | Type for returning which user to welcome and as what kind of member |
| 25-4 | `.value()` on `LoggedIn` | Leaves a value under a name in the session we’re about to start |
| 25-4 | `.as_ref()` | Method that lets us borrow the contents of an `Option` and keep the original value |
| 25-4 | `.and_then()` | Method that passes the contents of an `Option` on only when present and takes the `Option` that comes back as its result |
| 25-4 | `.value()` on `Session` | Method that looks up a value by name in a session and returns it as an `Option` |
| 25-4 | `.unwrap_or_default()` | Method that uses the default value for the type when there’s nothing inside |
| 25-6 | `UNIQUE` | Keeps the same value from appearing twice |
| 25-6 | `DO UPDATE` | Updates the original row when we already have the same value |
| 25-6 | `excluded` | Name for the row we couldn’t insert as a new one because a value was already there |
| 25-6 | `.then()` | Sets where to go after sign-in when there’s nowhere else to go back to |
| 25-7 | `.per_client()` | Counts by user. Uses the source IP address before sign-in. Locally, everyone shares one count in `hermet dev` |
| 25-7 | `.minutes()` | Sets how long a code works in minutes. Defaults to ten, with a range of one to 60 |

To find the local steps again, see 25-2 for `cp -R` to copy whole folders, 25-4 for `ls -t` to find files newest first, and 25-7 and 25-8 for `hermet dev cron` to run a scheduled job just once.

### On to the next chapter

So far, we’ve gone in order from the first form and ended up opening `/account`. What if Tanaka saves that URL in the browser’s bookmarks and starts right there the next day?

Next we’ll use `signin` just as we left it, signed out. This time we’ll start at the member page itself.

Next up — Chapter 26 — Building a members-only page
