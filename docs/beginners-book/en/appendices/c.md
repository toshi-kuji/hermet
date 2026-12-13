## Appendix C — Option, Result, and the question mark

Was the book missing from the shelf, or could you never get to the shelf in the first place? Either way, you’ve come back empty-handed. The shape of the value a program returns can tell you which happened. If a line is hard to read, start by finding two things. What value reaches you here, and what will the function you’re reading eventually return?

### Start with the question you want to answer

| Question | Example type | Possible answers |
|---|---|---|
| Did we find the book? | `Option<Book>` | `Some(book)` or `None` |
| Did the name field come through? | `Option<&str>` | `Some("Aki")` or `None`. The field can also arrive empty as `Some("")`. |
| Can we save the entry and direct the reader to the next page? | `Result<Redirect, Reject>` | `Ok` holds the destination. `Err` holds the reason we can’t accept the entry. |
| Could we read the table? If so, was the book there? | `hermet::Result<Option<Book>>` | `Ok(Some(book))`, `Ok(None)`, or `Err` with a reason |

If you’re working backward from an HTTP status code to one of the last two rows, check which function returned the value to Hermet. When the product page’s `load` returns `Ok(None)`, you get a 404. In the form in Chapter 14, accepting a submission and returning the destination in `Ok` gave us a 303. Returning `Reject::BadRequest` in `Err` gave us a 400. Sending back a page with the input that needed correcting, using `Reject::Invalid`, gave us a 422. In Chapter 17, we returned `Reject::Internal` when we couldn’t arrange for a notification and got a 500. Each of those errors was an `Err`. The reason inside it determined the number. Appendix E lists the codes if you’re starting with a response.

The angle brackets in `Option` tell you what you’ll get if there’s a value. Rust’s usual `Result` takes two types, the one you get on success followed by the one you get on failure. With `hermet::Result`, the error type is already set. You still have two possible answers, `Ok` and `Err`, even though you see only one type inside the brackets.

```text
hermet::Result<Option<Book>>
               └────┬─────┘
                    Did we find the book?
└─────────────┬────────────┘
              Could we run the search?

Value we received
├─ Ok
│  ├─ Some(book)     We searched and found a book.
│  └─ None           We searched and found no match.
└─ Err               Something went wrong during the search.
```

Figure C-1  Read the type from the book at the center outwards. Read the answer from the outer Ok or Err inwards.

#### Does seeing `Ok(None)` mean we’ll get a 404?

Suppose we’ve asked for the latest announcement about new arrivals. We’re about to read the first row from the database. No books have come in yet, so the table is empty. We get `Ok(None)`. Does that mean the store’s news page is missing, too?

Here, `None` means there hasn’t been a single announcement. Someone visiting for the first time might appreciate a line saying “We have no new arrivals to report yet.” So, inside the function that builds the page, we prepare a view with that sentence. The page is there, ready to read.

| Whose answer are you looking at? | What’s missing? | What the caller can do |
|---|---|---|
| `first`, which reads the first row from D1 | A matching record | Put a welcome message on the news page while we wait for the first entry. |
| `find`, which looks up a book by number | A matching book | Decide we can’t build a product page for that book. |
| `load`, which builds a page if the book exists | A page to return for this request | Hermet returns a 404. |

A quick way to find out is to start where you saw `None` and trace the calls back one at a time. If someone supplies a sentence along the way, that’s where the decision was made. If a function passes `None` along unchanged, the decision falls to its caller.

### Try four inputs to see how far each one gets

Let’s try a small program. Put the following in `answer.rs`, run `rustc --edition=2021 answer.rs`, then run `./answer`. We’ve put two titles we’d usually read from the table right in the program so you can try this with just Rust on your computer.

```rust
fn find(id: Option<&str>) -> Result<Option<&'static str>, &'static str> {
    let number = id.ok_or("Missing book number")?;
    match number {
        "1" => Ok(Some("Rust for Beginners")),
        "2" => Ok(Some("Introduction to Cloudflare")),
        _ => Ok(None),
    }
}

fn show(id: Option<&str>) -> Result<&'static str, &'static str> {
    let book = find(id)?;
    Ok(book.unwrap_or("Not on the shelf"))
}

fn main() {
    for id in [Some("1"), Some("2"), Some("3"), None] {
        match show(id) {
            Ok(text) => println!("Reply  {}", text),
            Err(reason) => println!("Stopped  {}", reason),
        }
    }
}
```

Here are the four lines we got.

```text
Reply  Rust for Beginners
Reply  Introduction to Cloudflare
Reply  Not on the shelf
Stopped  Missing book number
```

Start at the bottom with `main`. The `for` loop tries book numbers 1, 2, and 3, then tries the case where nobody supplied a number. Each number is a string in quotes, such as `"1"`. We’ve reserved `None` for the case where the number field itself never arrived.

Follow the call from `show` up to `find`. In the return type of `find`, the title sits at the very center, with an `Option` around it and a `Result` around that. We use `&'static str` for the reason a search failed, too. Both the titles and the reason are bits of text written into the program, so we can return them this way.

| Value passed by `main` | Answer from `find` | Answer from `show` |
|---|---|---|
| `Some("1")` | `Ok(Some("Rust for Beginners"))` | `Ok("Rust for Beginners")` |
| `Some("2")` | `Ok(Some("Introduction to Cloudflare"))` | `Ok("Introduction to Cloudflare")` |
| `Some("3")` | `Ok(None)` | `Ok("Not on the shelf")` |
| `None` | `Err("Missing book number")` | `Err("Missing book number")` |

In the third row, someone handed us a slip with a 3 on it. That gave us enough to look up the book and report “Not on the shelf.” In the fourth row, there’s no space for a book number on the slip at all. We stop before we can go looking. Something’s missing in both cases, and our answer depends on what it is.

### The first question mark — Stop here if there’s no value

Let’s build up the first line in `find` a piece at a time.

```rust
    let number = id.ok_or("Missing book number")?;
```

| How far we’ve read | Given `Some("1")` | Given `None` |
|---|---|---|
| `id` | `Some("1")` | `None` |
| `id.ok_or("Missing book number")` | `Ok("1")` | `Err("Missing book number")` |
| Add `?` | Take out `"1"` and assign it to `number`. | Return `Err("Missing book number")` from `find`. |

With `ok_or`, we choose the reason to give if the value is missing. The `?` examines the resulting `Result` to see whether to proceed. By the time we reach it, we’ve already made the decision to require a book number.

Suppose we get `Some("")`. Will `ok_or` look inside and reject the blank entry? An empty string inside `Some` still counts as a value, so we take it out and carry on. In this little example, no book matches that number. To turn away blank entries, check the text with methods such as `trim` and `is_empty` once you’ve received it.

### The second question mark — Keep going if the search ran, even with no match

Here’s the line in `show`.

```rust
    let book = find(id)?;
```

In our example the two functions use the same error type. We can write out the steps below and get the same four lines of output. To try it, replace just the line above.

```rust
    let book = match find(id) {
        Ok(value) => value,
        Err(reason) => return Err(reason),
    };
```

The `return` takes us back to the caller of `show`, the function containing this `match`. The `match` in `main` picks up the `Err` and prints “Stopped” before the reason. Seeing `?` doesn’t mean the entire program stops.

What if `find` returns `Ok(None)`? On the outside we have `Ok`. When `?` takes out what’s inside, `book` gets `None`. We’re still in the function.

```text
From find                        Just after ?                 After unwrap_or

Ok(Some("Rust for Beginners"))   Some("Rust for Beginners")   Rust for Beginners
Ok(None)                         None                         Not on the shelf
Err("Missing book number")       Never reached                Never reached
         └──→ show returns Err
```

Figure C-2  After one question mark, we still have the Option inside

We wrote `unwrap_or("Not on the shelf")`, so we use the title inside `Some` whenever there is one. Only `None` gets the message. Either way, we wrap the text in `Ok` and return it to `main`. When we were building a product page, we had another choice. We could leave `Ok(None)` intact and let Hermet know there was no matching page.

#### Sidebar — Can the reasons have different types?

The `match` we just wrote returned the reason for failure unchanged. When you put `?` after a Rust `Result`, it can also convert the error to the type the enclosing function returns, provided that conversion is available. Think back to the function that handled a form and waited for D1. We used `.await?` inside it, and the function as a whole returned `Result<Redirect, Reject>`.

Only certain pairs of types work together. If compilation stops at a `?`, compare the error type of the operation on its left with the error type after the function’s `->`.

**`From`** is a trait that describes how to create a value of one type from a value of another. You used this conversion when you wrote `String::from("Aki")` to make a `String` from a piece of text. This time, look at the reason we return when something goes wrong.

Leave `find` and `main` in `answer.rs` alone. Change just the opening line of `show` as follows. After the arrow, the `&'static str` to the left of the comma is the answer on success. The `String` to the right is the reason on failure.

```rust
fn show(id: Option<&str>) -> Result<&'static str, String> {
```

Recompile and you’ll get the same four lines. On the last line, `find` returned “Missing book number” as borrowed text. By the time `show` returned it, it was an owned `String`. The `?` in `let book = find(id)?;` could do the conversion on the way out as it returned the `Err`.

What if we decide to give each reason a number? Change just the `String` you wrote to `u32` and compile again. Here’s what we saw, with some lines left out.

```text
error[E0277]: `?` couldn't convert the error to `u32`
the trait `From<&str>` is not implemented for `u32`
```

The type in angle brackets in `From<&str>` is the original type of the reason. The `u32` after `for` is the type we’re trying to create. Only the bookstore can decide which number should stand for “Missing book number.” There’s no built-in `From` conversion between those types to make that choice for us.

Restore the original `show` to get the four lines back. Now you can see why we could write `return Err(reason)` in the `match` we used to spell out what `?` did. The error types are the same again. If you write out the `match` after changing the type, you’ll need to handle the conversion yourself as well.

### A function that returns Option can pass None straight back

Try this short example in a separate file called `read.rs`. When there’s no input, we’ve decided that saying it’s missing is enough. We can leave out the reason.

```rust
fn read(input: Option<&str>) -> Option<&str> {
    let text = input?;
    Some(text.trim())
}

fn main() {
    println!("{}", read(Some(" 1 ")).unwrap_or("Not filled in"));
    println!("{}", read(None).unwrap_or("Not filled in"));
}
```

Run `rustc --edition=2021 read.rs`, then `./read`. You’ll see “1” on the first line and “Not filled in” on the second. The return type of `read` is `Option<&str>`. If `input` is `Some`, the `?` gives us the string. We trim off the surrounding whitespace and return what’s left in `Some`. If it’s `None`, we return `None` from `read` right there.

Here the return value borrows part of the string we passed in. There’s only one borrowed input, so Rust can work out where the returned text came from. The titles we selected in `find` came from a different place. They were written into the program.

#### When you want a blank field to say “Not filled in”

Copy the last `println!` in `read.rs` and paste it right below the original. In the copy, change `read(None)` to `read(Some("   "))`. There are three spaces between the quotes. Run it again and look just below “1” and “Not filled in.” The third line is blank.

After `trim`, we were left with an empty string, which `read` put straight into `Some`. It’s still `Some` when we get to `unwrap_or`, so our “Not filled in” message never gets used. Overlook that distinction and a page meant to flag missing entries can end up displaying a patch of empty space.

| What the field sent | Does `trim` run? | What `read` returns | Display |
|---|---|---|---|
| `None` | No | `None` | Not filled in |
| `Some("   ")` | Yes | `Some("")` | A blank line |
| `Some(" 1 ")` | Yes | `Some("1")` | 1 |

If you want to show “Not filled in” for a blank field too, the place to make that decision is just after `trim`. If you need to know whether the field arrived at all, keep the first two cases separate. Which distinction helps will depend on what you want the reader to fix in the form.

### Compare what comes before the question mark with what the function returns

| Before `?` | Function returns | How we choose in this book |
|---|---|---|
| `Result` | `Result` | Use `?` to return early if the error can be converted to the required type. |
| `Option` | `Option` | Use `?` if it’s fine to return `None` as it stands. |
| `Option` | `Result` | If a missing value means failure, supply a reason with `ok_or`. Otherwise, handle the cases separately with something like `match`. |
| `Result` | `Option` | Decide first what to do with the reason for failure. If you want to pass it on, keep `Result` as the return type. |

The first function in `answer.rs` returns a `Result`. When we tried writing just `let number = id?;`, we got `E0277` because `id` is an `Option`. What we’d left out was the reason to give if the number was missing. Restore the line with `ok_or` and you can try all four inputs again.

When you’re unsure, write out the `match` you would have put in place of `?` just once. Can you write down the two decisions in your own words? “If there’s no number, turn the request down.” “If there’s no book, give the reader a message.” Once you can tell those apart, you can decide where to put a `?` and where to keep a `None`.
