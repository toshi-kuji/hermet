## Chapter 37 review — Make it possible to check the same things tomorrow

“Will the name still come out right when we get to two-digit member numbers?”

When Aki asked us that, the first thing we tried was making a name from the number 12. We took a line we’d written inside `of` in Chapter 25 and made it a function. When we put a single extra space in the resulting string, our local test could find it. Now, did we see the twelfth person read the correct greeting on their own screen?

The people we checked through the browser in this chapter were two fictional visitors who became members on our machine. If we want to check the twelfth person’s screen, we’ll add another check that prepares a seat for someone with that number. How far does what we know go, and what’s still unknown? We can give a slightly more precise answer to that first question now.

### What we have on hand

| Where | What we can check again |
|---|---|
| `testshop/src/members.rs` | Does member number 12 give us the display name we expect? |
| `testshop/src/pages/account.rs` and `account/who.html` | Do the type receiving the name and the field the template refers to match up? |
| `visit/first.mjs` | The first redirect when we request `/account` while signed out |
| `visit/form.mjs` | Can we enter an email address and reach the URL that asks for the six digits? |
| `visit/readers.mjs` | Can two people sign in locally and take turns reading, and does a third get redirected? (A person enters the six digits.) |
| `visit/auto.mjs` | Can we repeat the same sequence as `readers.mjs` without manual steps by reading the six digits from local email files? |
| `visit/dictionary.mjs` | Does the Chapter 36 dictionary still give us three results for “切り口” (cut edge) and one for “棚” (shelf)? |

In the end we could hand off both the dictionary results we’d counted by eye and the six digits we’d typed by hand to a program. At the end of Chapter 36 we asked, “Could we write it down and have a program check it for us?” This table gives us the answer.

### Check your understanding

1. You see `0 failed` at the end of a run. Where else would you look before saying the test you named has passed?
2. You accidentally added an extra period to the end of the display name. If `hermet check --full --mode local` passes, can you hand it on to the next person as is?
3. Someone who’s signed out opens the member page and spots a 200 in developer tools. What do you look at to find out whether they could read member information?
4. In `readers.mjs`, when both people find their own names, why go to the trouble of looking for the other person’s name too?
5. We got the right names for both people. But we never saw a `HIT` during the check. What remains of what we wanted to verify?
6. All that’s left is a note saying “Tried signing in by email.” If this was a record from our local store, what would you add?
7. `HERMET_MODE=local cargo test` reported `3 passed`. Why should we still run `hermet check --full --mode local` too?
8. `hermet dev --mode local --no-build --port 8837` stopped with `Failed: port 8837 on 127.0.0.1 is in use`. Should we just change to `--port 8838`?

### Answers and explanations

1. Look for `ok` on the line for the `members::keeps_the_whole_number` you wrote. Even if you chose the wrong name and no tests ran at all, the number of failures is zero.
2. Matching the string type alone can’t tell you how the name should look. If you added the period in `display_name`, use the name test. If you added it in the template, check the greeting that actually arrived. Compare where the period appears.
3. Look at which URL the request getting that 200 was for. Locally the initial `/account` gave us a 302 and the `Location` pointed to `/login?next=/account`. The contents of the following 200 were the sign-in page.
4. Even with the other person’s name right next to yours, a check for just “my name is there” would pass. Check separately that the other name and address appear nowhere in the HTML that arrived.
5. Whether we still get just the recipient’s own information when we reuse the shared part. Even if the screen looks identical, we tested different conditions if we made it from scratch each time.
6. Write that we used fictional addresses and read the six digits from local files, then note how far we got. We haven’t tested delivery to an actual inbox. We don’t need the digits themselves or cookies on a handover sheet.
7. `cargo test` compiles for this computer, leaving out `of` and `logout`, which have `#[cfg(target_arch = "wasm32")]` on them. In 37-3 when we passed an address in place of the number inside `of`, `cargo test` passed. Only `--full`, which compiles for the Worker, stopped.
8. Check what’s using port 8837 first. If `hermet dev` for the same `testshop` is still running, even a different port number will leave you at `Failed: a hermet dev is already running for mode local here`. Stop the previous `hermet dev` with `Ctrl + C`, then start again on port 8837.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 37-1 | Test | Set up conditions and check whether the actual result is what you expected |
| 37-1 | Unit test | Take a small part, like a single function, and test it on its own |
| 37-1 | `#[test]` | Marks a function so it can run as a Rust test |
| 37-1 | assert_eq! | A macro that checks two values for equality and reports failure if they differ |
| 37-1 | Expected value | The answer you decided in advance you wanted to get |
| 37-1 | Cargo.lock | A list recording the versions of the components (crates) you use |
| 37-2 | cargo test | A command that finds Rust tests, runs them, and reports results |
| 37-2 | HERMET_MODE | An environment variable telling Hermet which mode to use when reading site settings |
| 37-2 | --lib | Here, an option to limit a run to unit tests in the library |
| 37-2 | Regression test | A test to check that something that worked before a change still works |
| 37-3 | cargo check | A command that checks whether code compiles without making an executable file |
| 37-3 | Debugging | Narrow down the cause, fix the problem, and check the fix |
| 37-4 | Chromium | The browser Chrome is based on |
| 37-5 | Node.js | A program that can run JavaScript outside a browser |
| 37-5 | npm | A tool for downloading Node.js packages |
| 37-5 | redirect: "manual" | An option for Node.js’s fetch to receive the response without automatically following a redirect |
| 37-5 | assert.equal | With our settings, a method that checks equality including the type of each value and raises an error on a mismatch |
| 37-6 | Playwright | A tool for driving a browser from a program |
| 37-6 | getByLabel | A method for choosing an input field by the text of its label |
| 37-6 | getByRole | A method for choosing what to act on by its role and name on the screen |
| 37-6 | waitForURL | A method that waits for the page URL to reach the specified destination |
| 37-7 | readFileSync | Here, a Node.js function for reading the contents of a file as a string |

### On to the next chapter

Hidamari Books has another request. “We’d like tomorrow’s reading group to be just for the six people who signed up.”

We’ve already made a place that only people who’ve signed in can see. But are the people who can sign in and the people who signed up for tomorrow’s reading group the same group of people? In the next chapter we’ll check again who’s asking to use something and think about what the bookstore protects and where.

Next up — Chapter 38 — Security basics
