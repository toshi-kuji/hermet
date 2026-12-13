## Appendix J — Reading compiler errors

When you’re faced with line after line of `error` messages, look for one that names a file of yours. At the very bottom of a long message, you may just see that the build failed. The clue that helps you fix it is often higher up, where the compiler tells you what didn’t fit and where.

### Look up the words on your screen

| What you see | What to read first | What could have gone wrong at Hidamari Books? |
|---|---|---|
| `mismatched closing delimiter` with `unclosed delimiter` below it | The bracket that closed and the one still open | We wrote `label(member;`, leaving out the closing `)`. |
| `E0425` and `cannot find value` | The name Rust couldn’t find | We created `member` and used `membar`. |
| `E0061` and `arguments` | How many arguments you supplied and how many the function takes | We gave nothing to `label`, which takes a number. |
| `E0308` and `mismatched types` | The two types next to `expected` and `found` | We passed a string where a number belonged. |
| `E0308` and `found ()` | The last line of the block you want a value from | We put a `;` after the last expression. |
| `E0382` and `moved value` | The line where you handed the value off, before the one where you want to use it now | We handed over the string holding a name and then used it again. |
| `E0609` and `no field` | The fields on the type and the name you tried to read | We left the last letter off the `Who` field `display_name` in the HTML. |
| `E0277` and `couldn't convert the error` | The error types on either side of `?`, and `From` | We received a reason as text and tried to return it as a number. |
| `E0308` and `found future` | Do you have the work you’re about to wait for or the value after the wait? | We left `.await?` off the end of a D1 call. |
| `E0277` with `impl Future` and `?` | Did you get the result before applying `?`? | We forgot `.await` and wrote just `?`. |
| `E0631` and `function arguments` | Follow the registration in `manifest.rs` to the form function. | We changed the third argument from `FormData` to `String`. |
| `E0277` and `cannot be registered as a page` | The first line of the `load` you passed to `Page::at` | We added an argument of a type a page can’t receive. |

A single error number can have several fixes. For instance, you can see `E0308` when you pass the wrong thing in or when you return the wrong thing. Let’s use one short example to see how to tell the two apart.

### A file for trying one change at a time

Put the following in a new file named `member.rs`. The function inside is called `label`, just like the price label in Appendix A. A different filename keeps us from overwriting either `label.rs` or the executable `label` we made there. Leave the bookstore’s usual `members.rs` alone. We’ve taken just the part where we hand over a number and get a display name back and made a small example out of it.

```rust
fn label(id: u32) -> String {
    format!("Hidamari Member #{}", id)
}

fn main() {
    let member = 12;
    let name = label(member);
    println!("{}", name);
}
```

Compile with `rustc --edition=2021 member.rs`. On our Linux machine, the prompt came back without a word. Running `./member` then printed “Hidamari Member #12”.

From here on, change one spot at a time in this file and run `rustc --edition=2021 member.rs`. Restore these nine lines before moving to the next example. For a refresher on running a program, see “Keep a working file handy” in Appendix A.

### Follow the arrow to find the line to fix

Here’s what happened when we changed `12` on line 6 to `"12"`. This is the first part of the message we got with Rust 1.100.1.

```text
error[E0308]: mismatched types
 --> member.rs:7:22
  |
7 |     let name = label(member);
  |                ----- ^^^^^^ expected `u32`, found `&str`
  |                |
  |                arguments to this function are incorrect
  |
note: function defined here
 --> member.rs:1:4
```

Figure J-1  There’s a clue on either side of the line we changed, line 6

| Where to read | What we learn here |
|---|---|
| `error[E0308]` | The types don’t match. |
| `--> member.rs:7:22` | Start at line 7, column 22 of `member.rs`. |
| `^^^^^^` | Here the marks point to the word `member`. |
| `expected` | This spot needs a `u32`. |
| `found` | What actually arrived is a `&str`. |
| `note: function defined here` | Rust also shows us the definition of the function that set the required type. |

The first arrow points to line 7, where we called `label`. Where did that `u32` after `expected` come from? Follow the `note` below to line 1 and you’ll find `id: u32`. We’d like to keep that promise to take a member ID as a number.

Where did the `&str` after `found` come from, then? This time, trace `member` on line 7 back up the file. On line 6 you’ll find `let member = "12";`. Inside double quotes, even something that looks like a number is a string. Change that line back to `let member = 12;`.

```text
Line 1   id: u32           What the function asks for
              ↓
Line 7   label(member)     Where the two meet and the mismatch shows up
                 ↑
Line 6   member = "12"     What we prepared
```

Figure J-2  From the line with the arrow, trace back to the promise and the value we passed

### Same number, this time for one character at the end

Keep the promise on line 1 as it is. Add a semicolon to the end of `format!("Hidamari Member #{}", id)` on line 2. When we ran `rustc --edition=2021 member.rs`, we got `E0308` again. This time, look for these two parts.

```text
expected `String`, found `()`
help: remove this semicolon to return this value
```

Figure J-3  Rust suggests removing one character to return a value (excerpt)

Line 1 says `-> String`. We want the finished name as a string. By adding the semicolon we told Rust to finish the job of making the name right there, leaving the block in braces with no name to hand back. The value Rust found for this block was `()`.

Follow the `help` and take the `;` off the end of the `format!` line. When you suspect you’ve forgotten a semicolon, it’s tempting to scatter a few around. If you see `found ()`, check the other possibility too. Is there an extra one just to the right of the value you want to pass on?

### A letter out of place and an argument left out

Restore the original file, then change just `label(member)` on line 7 to one of the calls on the left below. Undo each change before trying the next so you can see which part of each message helps.

| Call on line 7 | Clues in the message | What to compare when fixing it |
|---|---|---|
| `label(membar)` | `E0425` and `cannot find value` | Compare the spelling with `member` on line 6. |
| `label()` | `E0061` and `1 argument but 0 arguments` | Line 1 asks for one thing. Put `member` back between the parentheses. |
| `label(member` | `mismatched closing delimiter` and `unclosed delimiter` below it | Put the `)` that matches the `(` after the function name back before the `;`. |

For the bottom row, the `error:` heading said `mismatched closing delimiter` and showed a closing brace. The words `unclosed delimiter` appeared beside an arrow in the diagram below the heading. If you’re scanning the headings for `unclosed` and don’t see it, look a little farther down. When Rust gets all the way to the end of a file without finding a closing delimiter, the heading itself says `this file contains an unclosed delimiter`.

Here, it’s tempting to delete the `}` that closes `main`. But look where `unclosed delimiter` points just below it. It’s the opening parenthesis on line 7.

The closing mark and the opening mark each give you a clue to the partner you need to find. A single extra bracket can make Rust group the expressions that follow in unexpected ways, leading to a string of complaints. Fix the first pair and compile again.

### When Rust tells you the value has already moved

This time, replace just the `println!` on line 8 of the original with the following two lines. We’d like to use the display name in one more place, so we’ve tried giving it another name first.

```rust
    let copy = name;
    println!("{} / {}", name, copy);
```

We got `E0382` and `borrow of moved value`. Look at the two markings separately this time. Here are the two marked lines from our output.

```text
8 |     let copy = name;
  |                ---- value moved here
9 |     println!("{} / {}", name, copy);
  |                         ^^^^ value borrowed here after move
```

Figure J-4  Where we want to use the value again and where we handed it off earlier

At the upper underline, we handed the `String` that belonged to `name` over to `copy`. At the lower underline, we tried to read the string again through the original variable, `name`. Calling a variable `copy` doesn’t make a second copy of what’s inside.

If all you want to do is read both, write `let copy = &name;` on line 8 to give the borrow a name. Line 9 can now read both. Once we’d made that change and compiled successfully, `./member` printed “Hidamari Member #12 / Hidamari Member #12”.

How you fix the same error can depend on whether you need to hold on to a borrow for a while or want two separate values you can change independently later. Even if `help` suggests cloning, decide which of those you need first.

### You edited HTML and the arrow points to Rust

When you’re building a page for Hidamari Books, the file you edited won’t always be at the tip of the arrow. In Chapter 37, we removed just the final `e` from `{display_name}` in `src/pages/account/who.html`.

| What we saw with `hermet check --full --mode local` | Where to go from there |
|---|---|
| `error[E0609]` and `no field` | Does that type have the field you’re trying to use? |
| `display_nam` | Check the spelling inside the braces in the HTML. |
| `&Who` after `on type` | Find the definition of `struct Who` in Rust. |
| `src/pages/account.rs:11:1` | Find the `hermet::template!` line that pairs the type with the HTML. |

That line was `hermet::template!(Who, "pages/account/who.html");`. It gives us two directions to follow. One is `Who`, the other is `pages/account/who.html` inside the quotes. The actual field on `Who` is `display_name`, so this time we put the `e` back in the HTML.

In this case `hermet check --mode local` without `--full` didn’t catch the difference. Even when you edit the same file, what you see depends on how far the checks went. To verify a fix, go back to the command that showed you the failure.

### If the arrow points to `?`, what did you receive?

We’ve seen `E0277` in several situations in this book alone. The end of the message points you to a longer explanation of the number. First, though, look just below the `?`. The words `From` and `Future` can send you in quite different directions.

#### There’s a type right after `From`

In Appendix C, when we changed the type of the reason returned by `show` to `u32`, this sentence appeared under `find(id)?`.

```text
the trait `From<&str>` is not implemented for `u32`
```

“There’s no conversion from `&str` to `u32`.” But the answer `find` wants to hand us is a title. Where would a `u32` come into that? If you’re stuck, read the last two words of `couldn't convert the error`. What `?` was trying to carry out of the function was the error on failure.

| Where to look | What we found |
|---|---|
| The second type in the `Result` returned by the function to the left of `?` | `&'static str`, a message saying the book number is missing |
| The second type in the `Result` returned by the function containing `?` | `u32`, the number this function wants to return as the reason |
| What we forgot to decide between the two | Which number stands for “Missing book number”? |

You can fix the error type and leave the title as text. In Appendix C, going back to the original `&'static str` did away with the need for a conversion. You’ll see the same error number if you put `?` directly on an `Option` when the function returns a `Result`. In that case, even before choosing a type for the reason, decide what kind of failure `None` should represent.

#### You see `found future` or `impl Future`

We tried two variations in our local copy of `src/pages/arrivals.rs` from Chapter 23. Here’s the correct line to find out whether we have an arrival report. Compare it with Figure D-1 in Appendix D.

```rust
    let latest: Option<Record> = shared.first(DB, sql, &[]).await?;
```

| What we left at the right end | Part of the message we saw | What to check |
|---|---|---|
| A `;` immediately after `)` | `E0308`, `expected`, `Option<Record>`, and `found future` | We want to know whether there’s a record. On the right we still have work we haven’t waited for. |
| `)?;` | `E0277`, `impl Future`, and a suggestion to use `await` after `consider` | Did we receive the result before checking for failure with `?`? |
| `).await?;` | The check passed. | After `.await` we have a `Result`. After `?` we have an `Option<Record>`. |

The two failures gave us different error numbers even though we fixed the same line both times. If you’ve already got `Option<Record>` on the left, leave it alone for a moment. Read the right side aloud. “Read the first row. Wait. Return if it failed.” How many of those steps did you write?

### When Rust points to a registration in `manifest.rs`

For the counter in Chapter 30, we registered what to do when someone pressed the button with `.form(Form::at("/add", home::add))` in `src/manifest.rs`. We edited an argument over in `src/pages/home.rs`. Even so, the first arrow pointed at `home::add` in `manifest.rs`, where Rust checks whether it can accept the registration.

```text
error[E0631]: type mismatch in function arguments
```

Here, a function’s **signature** describes which arguments it takes, in what order, and what type of value it returns. Look for `expected function signature` and `found function signature` farther down the message. We saw the following two lines together. The `_` stands in for type details left out here.

```text
fn(Deps, Option<_>, hermet::FormData) -> _
fn(Deps, Option<_>, std::string::String) -> _
```

Compare the third argument on each line. The form will supply `FormData`, while we said we’d take a `String`. All we changed was `_form: String` back to `_form: FormData` in the definition of `home::add`. The `help` also suggested wrapping the function in a closure. Restoring the form’s original argument let us leave the registration alone.

#### When the arrow points to a page

On the same counter, we added one `String` argument to `home::load`. This time the arrow pointed to the function we passed to `Page::at` inside `.page`. After `E0277` came `cannot be registered as a page`. When you see that, look for `load` in the `note` lines.

The explanation in this version described how to take the arguments you need in the order `Shared`, `RouteParams`, `Member`, and which forms of return value you can use. If you need a book number, consider `RouteParams` to extract part of the path. Building the shared part of the counter needed no arguments at all, so going back to `load()` passed the check.

The `note` also mentions layouts. Think back to what you changed, an argument or the view you returned, to choose which lines to read. Go back to the first line of the function you put after the path in `Page::at`. Is the thing you changed something Hermet hands you directly or something you need to get inside the function?

### Finding your way back through a long list of messages

1. Write down the command you ran. Did you compile Rust, run a check, or run a test that found a different value from the one you expected?
2. Near the first `error`, find your own filename and line. Start with just that one spot.
3. Look for clues that go together, such as `expected` and `found`, or `moved here` and `borrowed here`.
4. Fix one thing and run the same command in the same folder. If the first complaint is gone, move on to the next one that remains.

If you’d like to know more about an error number, try a command such as `rustc --explain E0308`. The **`--explain`** option asks your local Rust compiler for an explanation and examples for the number you give it. You’ll see a general description followed by short examples. When you return to your bookstore, start at the first arrow again and trace which value on each side corresponds to the one in the example.
