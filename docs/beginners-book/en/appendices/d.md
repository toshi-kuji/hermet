## Appendix D — The basics of asynchronous work

“I’ve asked someone to look it up.” “I’ve got the answer.” What can happen in between? You need the answer before you can put a book title on the screen. Meanwhile, the person who typed in the search box is free to change what they wrote. When you lose your place in asynchronous code, start by asking which piece of work you’re waiting for before you can carry on.

### Start with the line in front of you

| What you see | Where to look | What to ask |
|---|---|---|
| Rust’s `async fn` | The function name and what follows `->` | What will I get when the work is done? |
| Rust’s `.await` | To the left of the dot | Which result do I need? |
| Rust’s `.await?` | First up to `.await`, then the `?` | Wait for the result. Then decide how to handle a failure or other outcome. |
| JavaScript’s `async` | The `await` inside the function | How far will we get before we wait for a result? |
| JavaScript’s `await` | Immediately to its right | What has to finish before we can go on? |
| A second `await` along the way | The first result and what we pass to the second operation | Does the next job need the first answer to get started? |

In Rust, put `.await` to the right of the work you want to wait for. In JavaScript, put `await` to its left. The words look similar, but there’s also a difference in when the code inside the function starts running. Let’s begin with a line you’ll see often.

### Reading “wait” and “return on failure” separately in Rust

Here’s a line from the expected arrivals page in Chapter 23, in `src/pages/arrivals.rs` in the `dashboard` site. The arrivals board in Chapter 32, in the site called `arrivals`, has a different file.

```rust
    let latest: Option<Record> = ctx.shared().first(DB, sql, &[]).await?;
```

You get an `Option<Record>` only once you’ve read all the way to the end of the line. Somewhere in the middle, we go from waiting for the answer to having it in hand. Stop there for a moment.

```text
ctx.shared().first(DB, sql, &[])  Read the first row from D1
             ↓
           .await                 Wait for the result
             ↓
    Result<Option<Record>>        Success or error?
             ↓
             ? ─── Err            Return an error from load
             ↓
        Option<Record>            We’ve finished looking
          ├─ Some(row)            We found a report
          └─ None                 No reports yet
```

Figure D-1  Where we wait for a query and where we decide what to do with the result

A **Future** represents unfinished work that can yield an answer as we make progress on it. We met one in Section 11-7 when we waited before reading the clock. Here it’s the part to the left of `.await`. Once we’ve finished waiting, the result tells us, among other things, whether the read from D1 succeeded. Now `?` can take the value out of `Ok` or, if we got an `Err`, return an error from the current function.

We might still be waiting for an answer. Or we might have an answer that says there are no arrival reports. When you see `None` here, the search is already over.

| What happened at the bookstore | How far we got on this line |
|---|---|
| We just asked for a read. | The result of `.await` isn’t available yet. |
| An error occurred during the read. | We get an `Err` from `.await` and return at `?`. |
| We read the table and found no records. | `latest` gets `None`. |
| Report 32 listed zero copies. | `latest` gets `Some`, and the `copies` inside it is 0. |

### Sometimes you can wait without a question mark

In Chapter 11 we slipped this line in just before reading the time of a visit. It lived in `src/components/access.rs` just long enough for us to see the difference in timing. We took it out at the end.

```rust
    worker::Delay::from(std::time::Duration::from_millis(1200)).await;
```

All we need here is to wait for the specified time to pass. When the wait is over, there’s no result to sort into `Ok` and `Err`. The statement ends with a semicolon right after `.await`.

```text
Our local clock example        Time since the request went out

End of shared HTML             0.010 seconds
Access time arrives             1.214 seconds
End of document                1.215 seconds
```

Figure D-2  What the receiving end recorded on a run with a 1,200-millisecond delay

The wait was in the Server Island that read the time. In our local test, we received the shared part of the page before that answer came in. Your readers may see different timings. There’s also a difference between when the data arrives and when the browser draws it on the screen.

### Two places to wait in JavaScript

When we searched for titles in Chapter 16, we waited twice as we read the response. Here’s the relevant part of `src/components/search.html`, including the decisions we made along the way.

```js
        const response = await fetch("/api/books?q=" + encodeURIComponent(q));
        if (mine !== turn) return;
        if (!response.ok) {
          status.textContent = "Search failed. Check your input and try again.";
          return;
        }
        const reply = await response.json();
        if (mine !== turn) return;
```

After the first wait, we can check the status code to see whether the request succeeded. The second wait takes us through receiving the body and reading it as JSON. When the browser gets an answer from `fetch`, the rest of the body may still be coming in.

There’s something the customer can do during either wait. They can start typing the next title. So after each wait, we check the number we wrote down against the current number.

```text
Customer     Searches for Rust      Enters the next search term
                     ↓                        ↓
First search    Save mine              turn changes
                     └────── Wait ────────────────→ Compare the numbers
                                                           ↓
                                           If they differ, leave the
                                           screen as it is
```

Figure D-3  When to leave the screen alone even if the result is correct

| What we tried locally | How we could tell the cases apart |
|---|---|
| No books matched. | We got a successful response with an empty array in `titles`. |
| The search terms were invalid and we got a 400. | We received a response, but `response.ok` was `false`. |
| The text we received couldn’t be read as JSON. | Reading failed and we went to `catch`. |
| Only the earlier search came back late. | The numbers differed, so we kept the newer screen. |

Could we combine the two waits? Here, the very thing we need for the second step, `response`, is the answer to the first. What we can start early depends on which answers each job needs.

#### Why compare `mine` and `turn` again?

Suppose you search for “Rust” and then “Cloudflare.” If the two searches overlap, the answer to the one you typed first might arrive last. That’s why we wrote a number down in `mine` and compared it with `turn`, which advances each time you edit the input or submit a search.

Let’s freeze the action at a few points to see how the numbers could match the first time and differ the second. For simplicity, suppose the number was 5 when we sent the first search. We’ll paste the next term in a single operation.

| What’s happening | First search’s `mine` | Screen’s `turn` | What we can decide right then |
|---|---|---|---|
| Send “Rust.” | 5 | 5 | Show “Searching…” |
| Resume after `fetch`. | 5 | 5 | We can check the status code and start reading the body. |
| Change the input to “Cloudflare.” | 5 | 6 | Clear the previous results and message. We haven’t sent the next search yet. |
| Finish reading the first body. | 5 | 6 | Stop work on the old search here. |

At that last moment, the search result itself could be perfectly accurate. But imagine seeing just *Rust for Beginners* pop up below a box that now says “Cloudflare.” You’d think the new term had turned up that title. That brief interval before you press Search again is one reason we advance `turn` as soon as the input changes.

Take one more look at what happens if the body is malformed and we can’t continue past `response.json()`. We also put `if (mine !== turn) return;` at the top of `catch`. The failure might belong to an old search, so we need the same check before we display “Couldn’t read the response.”

### Does the code inside start running when you call the function?

Watch out for this when you switch between Rust and JavaScript. Both spell the word `async` the same way. You can try two short examples locally in fresh files outside the site you’re working on. If you only have the tools for one language, go ahead and try just that one.

#### In Rust, call the function and leave it at that

Save this as `start.rs`.

```rust
async fn count() -> u32 {
    println!("Counting copies");
    12
}

fn main() {
    println!("Before the call");
    let _work = count();
    println!("After the call");
}
```

Use the same edition as in Appendix A. Run `rustc --edition=2021 start.rs`, then `./start`.

You’ll see just two lines, “Before the call” and “After the call.” We reached the call to `count()`, yet “Counting copies” never appeared.

Calling a Rust `async fn` returns a Future. That’s what we put in `_work`. In this example, `main` ends without anything ever moving that work forward. The `.await` we saw at the beginning comes in when we need the result and want the work to progress until we have it.

“Then who started the work when I wrote the bookstore’s `load`? I never called it myself.” Once you register how to build a page, Hermet takes care of calling the function and waiting for its result. Even if there’s no `.await` anywhere in the function you wrote, the caller still waits for its answer.

#### Put the same three statements in the same order in JavaScript

If you have Node.js, save the following as `start.mjs` and run `node start.mjs`.

```js
const count = async () => {
  console.log("Counting copies");
  return 12;
};

console.log("Before the call");
const work = count();
console.log("After the call");
console.log(await work);
```

```text
Rust                          JavaScript

Before the call               Before the call
                              Counting copies
After the call                After the call
                              12
```

Figure D-4  We called both functions. How far did each get?

When you call an `async` function in JavaScript, the code inside starts running. There’s no `await` inside this version of `count`. “Counting copies” appears right away, between “Before the call” and “After the call.” If there’s an `await` inside, the function can pause there before continuing.

In JavaScript, a **Promise** lets you receive the value of a successful operation or the reason it failed later on. That’s what we stored in `work`. On the last line, `await work` gave us the successful result, 12, and we printed it.

### Before you change where you wait

On the expected arrivals page in Chapter 23, another `.await?` follows the D1 query from Figure D-1. It reads a notice about pickup options from KV. Does that second operation have to wait for the first to finish?

```rust
    let note = match ctx.shared().kv_text(NOTICES, "note").await? {
        Some(value) => value,
        None => String::from("Please ask at the store about pickup options."),
    };
```

What did we pass to the KV read? Just `NOTICES` and `"note"`. We used neither the arrival report number nor the number of copies. We can go looking for the store’s notice before we know how many copies are coming. Compare that with `response.json()` earlier.

#### How much of the wait could overlap?

Suppose the D1 read takes 80 milliseconds and the KV read takes 50. We’re doing the arithmetic on paper, leaving out the time it takes to make sense of the contents and write the text. These are hypothetical times. The savings in a real application will vary.

| Approach | Waiting for D1 | Waiting for KV | Time until we have both |
|---|---|---|---|
| One after the other, as in the bookstore | 0–80 ms | 80–130 ms | 130 ms |
| Suppose we start both together and the waits overlap | 0–80 ms | 0–50 ms | 80 ms |

When we use `.await` in sequence, the waits add up. If the two reads are independent, we could consider a way to make progress on both at once. Remember Figure D-4. Simply calling a Rust `async fn` twice and holding on to both Futures leaves both function bodies waiting to start.

One option is **`join!`**, a macro in the `futures-util` crate that drives multiple Futures concurrently and waits for all the results. It’s outside Rust’s standard library, so you’d need to add a crate to the site’s `Cargo.toml`. We don’t use it in this book’s projects. If you’d like to try it, check the crate documentation first to see which features you need to enable for `join!`.

So far in our calculations, both reads succeeded. Now suppose the D1 read fails. In the bookstore’s original sequence, we’d leave at the first `?`, before the KV read even starts. If we start work on both right away, the KV read could already be done by the time D1 reports an error.

If the second job is “read a notice,” the cost is one unnecessary read. Suppose it’s “notify the customer that the books are in.” It would be awkward to send that message and only then discover that we couldn’t record the arrival. Even if the second job never uses a value from the first, we might want to know the first succeeded before we go ahead.

#### Deciding what should wait for what

| What you want to do | Where to start tracing |
|---|---|
| Show part of the page early | Is the wait in the whole page’s `load` or in a component we build separately? |
| Keep an old search from overwriting the screen | After the wait, did we check whether the result still belongs on this screen? |
| Send the reader to the next page once a write is complete | Do we get the result of the write and have a chance to return on failure before we send the reader on? |
| Let two waits overlap | Is it safe to start the second job without the first value or confirmation that the first job succeeded? |
| Let two people increment the same number | Between reading the number and writing it back, do we stop to wait for an answer from someone else? |

That last case in particular can get trickier if we add more places to wait. Remember `Tally` in Chapter 30, the reading group counter that tracked the morning and evening groups? Once we’d read the count from the Durable Object’s own storage, we added one and wrote it back without waiting for any other communication. If other work could move forward in between, would it still be safe to write back the number we’re holding?

Next time you reread a long function, pick one number or name you had in hand just before an `await`. While you’re waiting, who could change what? That’s a good way to find the thing you’ll want to check again once the wait is over.
