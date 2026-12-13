## Chapter 11 review — Where do we write the time?

Aki, the owner, wants to put three things on the notice for story time.

- The location, by the window upstairs
- The time you opened this page
- The ticket number for the child taking part

They’re all part of the notice for the same event, so Aki would like people to be able to read them on a single page. Can we print all three in the morning?

### Think like the person who gets the slip

The location is the same for everyone. If it stays put once it’s decided, we can give the notice we first made to the next person, too. On our clock page, that’s the top line.

For the time someone opened the page, we’ll want to check the clock afresh when the next person comes along. We can read the clock without knowing anyone’s name. This time we can use the job on the bottom line just as it is, our first Server Island from this chapter.

So will putting the ticket number on the bottom line, too, take care of it?

Here we have one more job. We have to check who can see which child’s number. Making our program run on every request won’t make that decision for us. What we’ve verified with the clock so far goes as far as making a line each time.

Until the person at the desk has finished checking, we’ll show a message with no number. If we can’t confirm it’s okay, we’ll leave the number out. We’ll also want to read the “Checking” message first to make sure no one else’s ticket number or name has slipped in. A message written into the shared HTML is still in the recipient’s hands even after it disappears from the screen.

### Which sheet answers which question?

| What we want to check | What we opened on our computer |
|---|---|
| Could we use a copy on the second visit, too? | Select `clock` in Network and look for `x-hermet-renderer-cache` in Headers. |
| Did the message really arrive even if we missed it? | Response for the same `clock`. Look before the paragraph with the access time. |
| Does the message go away once the time arrives? | The second line under the heading on the browser screen. |
| How much time did the Server Island take? | `data-ms` on `hermet-patch` in the same Response. |
| Do the numbers keep changing after loading finishes? | The record we made by copying the times onto paper and waiting without reloading. |

Just hearing “The numbers came up!” doesn’t tell us what we delivered along the way. When our question changes, we can set our notes aside and look at the records that came with the page.

### Check your understanding

1. `x-hermet-renderer-cache` said `HIT`. Even so, you saw a different access time from the last visit. Which part did we reuse?
2. Before the message gave way to the time, did the browser make another request just for the time? Where in the developer tools can you find a clue?
3. Where do you look for the spelling that has to match the `access` in `data-island="access"`? Do you need to rename the function `access`, too?
4. You added a one-second wait just before `render` reads the clock. Can you subtract the top and bottom times to check whether it really waited a second?
5. You’ve left the page open for three minutes and the “Access time” numbers haven’t advanced. What do you check first?

### Answers and explanations

#### 1 The top numbers and the message came from the copy

We reused the shared HTML prepared by the Renderer. It includes the time the page was made and a message to show while we wait for the access time. The Gate prepares the bottom time again for this request. The line from the Server Island was something we never kept in the first place.

#### 2 Read one document all the way to the end

For our clock, Response for a single `clock` included both the message for the wait and the paragraph with the numbers. The browser has no need to request another page for the time. The paragraph with the numbers arrived near the end of the document, wrapped in a `hermet-patch` with `for="access"` on it.

#### 3 Left and right of the colon

In `src/pages/clock.rs`, look at `islands` inside `hermet::template!`. The `"access"` to the left of the colon is the one that needs to match. To the right, we write the path to the function to call. The function can keep the name `render`. If the spellings don’t match, `hermet check --full` will point to `"access"` in `clock.rs` to let you know.

#### 4 What subtracting two times can’t tell you

The top time might come from HTML we made earlier. The bottom time is the one we read after we finished waiting on this visit. We don’t know when we started waiting this time, so subtraction alone won’t tell us. On the first visit right after saving a file, the two lines are made on the same visit, so the difference can look close to the length of the wait. That’s just a coincidence, too. To check, read `data-ms` in the same Response. The difference between those two numbers gives the milliseconds the Server Island’s work took.

#### 5 We’re still looking at the same sheet

Check whether you’ve sent a new request. If you’ve just left the page open, the numbers are staying still exactly as we intended. Try requesting the page again and see what happens.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 11-1 | Server Island | A part of a page made at the Gate for each request. We heard the name in Chapter 1 and made our first one here. |
| 11-2 | Access time | Here, the time when the server that received the request read the clock to make that line |
| 11-3 | Session (concept) | A way to treat several requests as one continuous interaction |
| 11-3 | Session | The Hermet type for sign-in information |
| 11-3 | GetDeps | A type that gathers what a GET handler needs to use resources such as a database |
| 11-4 | data-island | The HTML attribute that marks a spot for a Server Island |
| 11-4 | Placeholder | Something that holds a spot until the content arrives |
| 11-4 | islands | Signals a list pairing template markers with the functions that make the components |
| 11-6 | hermet-patch | A tag wrapping a fragment the Gate delivers later. `for` gives the destination and `data-ms` records the timing. |
| 11-6 | Streaming | Sending parts of a single response as they’re ready so the recipient can start using them early |
| 11-7 | Duration | A type for a length of time |
| 11-7 | Delay | A type a Worker can use to wait for a specified amount of time to pass |
| 11-7 | .await | A way to wait before continuing this task until the result of the work on the left is available |
| 11-7 | Asynchronous processing | A way to let other work move forward while one task waits |
| 11-7 | Future | Something in Rust you can make progress on to eventually get a result |

### On to the next chapter

You have `bookshop/clock` on your computer, `/clock` is still set to `.until_deploy()`, and the Server Island `access` makes the bottom line each time. The local server is stopped. Both the top and bottom clocks had finished their jobs by the time the page arrived.

How many books do we have to take up to the room? It’d be a nuisance to go all the way back to the front desk at the entrance every time we take out one book. Next, let’s give the browser the job of increasing a number each time we press a button in front of us after the page arrives.

Next up — Chapter 12 — Building components that run in the browser
