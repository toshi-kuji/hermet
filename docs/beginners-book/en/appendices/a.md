## A guide to the appendices

The twelve appendices that follow are here for the day you want to look up something you’ve met in the main text. Use them in any order. Each one starts with a table you can search by the problem you’re facing or the piece of code in front of you. The right column points you back to the section where we used it. Find a likely entry, then turn back to that section to recall what was happening at Hidamari Books.

The examples in Appendices A, B, C, D, F, and J run outside a Hermet project with tools such as Rust, Node.js, and SQLite. They leave the files and database of the store you’re working on alone. Appendices G, H, and I help you look up commands and settings and find out what they do. You won’t need a real Cloudflare account to follow along.

## Appendix A — Rust syntax at a glance

Look at `book: &Book` and `book.title`. Which one says you’re borrowing a book, and which one looks up its title? Find the unfamiliar part just as it appears in the left column. The section numbers on the right take you back to the moment we needed it.

### Look up a symbol

| What you see | How to read it | Go back to |
|---|---|---|
| `let name: &str = "Aki";` | Name to the left of `:`, type to the right. The value goes after `=`. | 5-3, 5-7 |
| `title: String::from("Rust for Beginners"),` | When making a value for one book, the field name is on the left and the value on the right. | 6-1 |
| `price_yen: u32,` | Inside a `struct` definition, the field name is on the left and its type on the right. | 5-2, 18-8 |
| `String::from` | Follow the names separated by `::`. Here we want the `from` provided by `String`. | 5-1 |
| `crate::components::book::Book` | Start at the top of the current crate, follow `components` and `book`, and use the final `Book`. | 6-7 |
| `book.title` | After the dot, name the field you want from this book. | 5-4 |
| `books.len()` | A name after the dot followed by `()` calls a method on that value. | 6-2 |
| `find(id)` | Call `find` and pass it the value in parentheses. | 7-6 |
| `println!("{}", text)` | The `!` after the name marks a macro. The value of `text` goes where the `{}` is inside the quotes. | 6-1 |
| `&books` | Borrow the collection and leave ownership where it is. | 6-3, Appendix B |
| `&Book` | In a type position, a reference to a `Book`. | 6-3, Appendix B |
| `&str` | Borrow a string slice to read. | 5-3 |
| `&'static str` | A borrowed string slice that’s valid for the life of the program. | 5-3, Appendix B |
| `-> Option<Book>` | This function returns a value of type `Option<Book>`. | 7-6 |
| `Some(book) =>` | Inside a `match`, if the pattern on the left fits, use the expression on the right. | 7-7 |
| `_ =>` | Handle whatever reaches this line after missing the earlier patterns. | 20-4 |
| `_params` | A parameter name starting with an underscore. We take the argument but don’t plan to use it. | 7-5, 11-3 |
| `==`, `!=` | Check whether two values are equal or unequal. | 7-6, 24-3 |
| `?` | Look inside the result on the left and return early from the function if we can’t continue. | 7-7, Appendix C |
| `.await?` | Wait for completion, then apply `?` to the result. | 11-7, 18-8, Appendix D |

The same symbol can read differently depending on where it appears. In `&Book`, `Book` is the name of a type. In `&books`, `books` is the name of a variable. When in doubt, go back a line and see whether you’re in the middle of specifying a type or passing a value.

#### A trap when searching for code

The word `title` is handy when you’re looking for an example with a book title. On its own it can turn up the HTML for the title of the whole page, the template that displays a book title, and the Rust that supplies it. Try adding just a little punctuation to reflect what you’re looking for.

| What you want to know | Search for | Once you find it |
|---|---|---|
| What appears on the browser tab? | `<title` | Go back to the layout and see what went into it. |
| Where does the book title go on the product page? | `{title}` | Find that HTML filename in Rust and read the first argument to `hermet::template!`. |
| What type can the title field hold? | `title:` | Inside a `struct` definition, the type is on the right. You may also find code that constructs a value. |
| Which book did we get the title from? | `.title` | Trace the name to the left of the dot back through the same function. |

In `Book { title, price: 2800 }`, the local variable and the field have the same name, so you can supply the title without writing a colon. If searching for `title:` turns up only a type definition, search for the name of that type next. Each clue gets you a little closer to the particular book you’re after.

### Keep a working file handy

To try a single Rust file in the appendices, we’ll use commands of the form `rustc --edition=2021 filename.rs`. An **edition** tells Rust which generation of rules, including syntax, to use when reading the source code. We specify `2021` to match the Hermet examples in this book. A failed compilation can leave an old executable on disk. Whenever you see a pair of commands like the ones below, run the second to check the result only after the first succeeds.

The terminal commands here are written for Linux and macOS. On Windows, `rustc` gives the executable a name ending in `.exe`, such as `label.exe`. On the second line, type `.\label` in place of `./label`. Make the same adjustment when you see similar pairs of lines in Appendices B, C, D, and J.

Let’s print two book price labels in the terminal. Put the following program in a file called `label.rs`. You can try it with Rust alone, outside your Hermet project.

The `Book` in Chapter 6 kept the price as a string such as `"2,800"`. That was enough to put it straight on the screen. Here we’ll use the integer type `u32` so we can add or compare prices later. We used the same idea in Chapter 18 when we read the `price_yen` column as a `u32`.

```rust
struct Book {
    title: String,
    price: u32,
}

fn label(book: &Book) -> String {
    format!("{}  ¥{}", book.title, book.price)
}

fn main() {
    let mut books: Vec<Book> = vec![Book {
        title: String::from("Rust for Beginners"),
        price: 2800,
    }];
    books.push(Book {
        title: String::from("Introduction to Cloudflare"),
        price: 3200,
    });

    for book in &books {
        println!("{}", label(book));
    }
    println!("Total books: {}", books.len());
}
```

Run these two lines in the folder where you saved the file.

```sh
rustc --edition=2021 label.rs
./label
```

```text
Rust for Beginners  ¥2800
Introduction to Cloudflare  ¥3200
Total books: 2
```

There’s no instruction to print anything inside `label`. It returns the line it made with `format!` to the `println!` in `main`. You can read the part that puts the words together separately from the part that decides where to send them.

#### From the first line of a function to the call

Read `fn label(book: &Book) -> String` as the person calling it. You want to know two things, what to pass in and what you’ll get back. Whether the label includes a currency symbol is more than you can tell from that first line.

| Part to read | What it tells you here | Clue where it’s called |
|---|---|---|
| `fn label` | The function’s name | Search for `label(`. The one with `fn` is the definition. |
| `book:` | The name for one book inside the function | The caller can use a different variable name. |
| `&Book` | Borrow one book to read | A `for` loop borrowing the collection can pass the item straight in. |
| `-> String` | You’ll get a string for the label | That line fills the `{}` in `println!`. |

Try replacing the line starting with `for` and the line after it with these three lines. We’ll use `item` for one book and `text` for the string we get back. Keep the existing closing `}`.

```rust
    for item in &books {
        let text = label(item);
        println!("{}", text);
```

Compile and run again. You’ll get the same two labels and the same count. The `book.title` inside `label` stays as it was. It’s easier to see now that we chose names in two different places. They just happened to be `book` in both places before.

If you’re nervous about renaming a variable, think of `item` and `book` here. When you pass arguments to a function, match the order and types. When a template reads a field, match its name. If you rename `title` to `name`, remember to check `{title}` in the HTML linked by `hermet::template!`, too.

### Which side of the line should you edit?

| What you want to do | Look again at | How to decide |
|---|---|---|
| Add a field to a book | `struct Book` | Check the name and type. You’ll need that name when creating a value, too. |
| Correct the price of this book | `price:` inside `Book {` | Our example takes `2800` or `3200`. The value `"¥2800"` is a string. |
| Add the yen sign | The first string in `format!` | The price can stay an integer while we’re working with it as data. |
| Find how many books to display | `books.len()` | This counts elements. It doesn’t add up numbers inside them. |
| Look at the same shelf again later | `for book in &books` | Borrow the collection as you loop and you can still use `books.len()` at the end. |
| Pass a book to the label maker | `label(book)` | In this loop `book` is already a reference, so pass it as it is. |

### Tell similar brackets apart

Here’s a way to put just the two prices side by side and check the first one. Put this in a separate file called `prices.rs`.

```rust
fn main() {
    let prices: [u32; 2] = [2800, 3200];
    let first = prices[0];
    let text = if first == 2800 { "Checked" } else { "Check this" };
    println!("{}", text);
}
```

Run `rustc --edition=2021 prices.rs`, then `./prices`. You’ll see “Checked.” The expression `prices[0]` gets the first value. Notice the difference between the 2 for “how many” and the 0 for “which position.”

| Form | What it specifies | Go back to |
|---|---|---|
| `[u32; 2]` | The type of an array holding exactly two integers | 6-2 (there we used `[Book; 2]`) |
| `[2800, 3200]` | The two values in that array | 6-2 |
| `prices[0]` | The first value. An index outside the array stops execution. | 6-2 (there we used `books[0]`) |
| `Vec<Book>` | A collection of books of one type that can grow or shrink | 6-2 |
| `vec!` | Make a `Vec` from the values in the square brackets that follow. | 6-2 |
| `Option<Book>` | One book or no book | 7-6 |
| `Result<Redirect, Reject>` | Where to go on success or the reason for rejection on failure | 14-6, Appendix C |
| `(name, kind)` | Group two values whose order matters, or give each a name when you receive them. | 34-6 |
| `()` | In `len()`, no extra arguments. In a type position, the unit type with no other contents. | 6-2, 23-4 |

Look back at the `if` line, too. Both `"Checked"` when the condition holds and `"Check this"` when it doesn’t are strings we can give directly to `text`. When you use `if` to get a value like this, make sure both routes give you an answer of the same type.

### Look for the semicolon

| Example | Where the break comes | How to read it |
|---|---|---|
| `let first = prices[0];` | After assigning the value | One statement ends here. |
| Statement starting with `books.push` | After adding a book | Put `;` after the closing parenthesis and move on. |
| `format!("{}  ¥{}", book.title, book.price)` | No `;` at the end of `label` | The resulting `String` is the function’s answer. |
| `[u32; 2]` | Inside the square brackets | Part of the array type. Element type on the left, count on the right. |

If Rust says a function is missing the `String` it should return, compare `-> String` with the line just above the closing `}`. You can make a line of text and still lose it as the function’s answer by putting a `;` at the end to finish the statement. For an early exit with an answer, look for `return`.

### Which way to branch?

| What you want to follow | Look for | Example in the book |
|---|---|---|
| Choose between yes and no | `if`, `else` | 6-6 Is the shelf empty? |
| Cover each possible shape of a value | `match`, `=>` | 7-7 One book or none |
| Handle just the pattern that fits | `if let` | 23-5 Report a task only if it failed. |
| Return early if the pattern doesn’t fit | `let` with `else` | 31-3 Return a missing page for an unknown book. |
| Do the same thing one item at a time | `for` with `in` | 6-3 Take two books in order. |
| Pass a short function on the spot | A closure, with parameters between two vertical bars | 20-5 Prepare cache tags. |

Take `|_| vec![String::from("notice")]`. The single `_` between the bars says we’ll accept one value and leave it unused. After the second bar we make a collection containing `notice`. When we added cache tags we wanted to return the same tag for every page.

Just to the left of those bars is `.tags(`. We’re passing `tags` a closure that runs when the tags are needed. If the timing seems harder to follow than in a statement starting with `let`, look for the bars first, then go back to the name of the thing that receives the work.

### Find a name from outside the file

Following `book.title` into a particular book won’t tell you where `Book` is defined. Look at the top of the file first. An entry starting with `use` can lead you back to the source of a short name.

| Clue | What to look for | Go back to |
|---|---|---|
| `mod` | The name of a module made available here. If it’s in another file, trace the location. | 6-7 |
| `pub` | A name made available from outside. A type and its fields can each have their own setting. | 6-7, 34-4 |
| `use` | Which names you can use in short form in this file | 6-7 |
| `#[derive(serde::Deserialize)]` | Whether a row you read back matches the fields of the type just below | 18-8 |
| `#[derive(serde::Serialize)]` | Which fields go into a value written out for an API or other destination | 16-3, 29-2 |
| `#[derive(Debug)]` | A way to display the contents of a value for inspection | Sidebar below |
| `#[cfg(target_arch = "wasm32")]` | What’s included only when building for Wasm | 26-7 |
| `hermet::template!` | Which HTML file we connected to the type used for display | 5-5 |

In Chapter 16 we could write the shorter `#[derive(Serialize)]` because we’d put `use serde::Serialize;` at the top of the file. Either spelling requires setting up `serde`. When you want to give `rustc` just one file, like our price labels, you can inspect the contents of a value without `serde`. Rust comes with `Debug` built in.

**`Debug`** is a trait that defines a way to display a value’s contents for the programmer to inspect. Put `#[derive(Debug)]` just above the type to give it a `Debug` representation. We used `format!` to write something for the customer. Here we’re asking a question as we work. “What’s actually in this value right now?”

#### Sidebar — See everything in one book

Put `label.rs` back in its original form. Let’s see the data for one book before we turn it into a price label. Add `#[derive(Debug)]` just above `struct Book`. Inside the `for` loop, add the following line just before the one that prints the label.

```rust
        println!("{:?}", book);
```

The `{:?}` asks for the `Debug` representation of the value that goes here. A `?` inside this format string has no power to end the function early. After compiling and running again, we got this line above the first label.

```text
Book { title: "Rust for Beginners", price: 2800 }
```

The title is followed by a price stored as an integer. The yen sign only goes on when we make the label next. The layout of debugging output can change, and the contents of fields can stay behind wherever you send that output. Try this with fictional books only. Avoid printing entire records of members or values used for authentication.

If the part you’re having trouble reading is around an `&`, follow the borrow in Appendix B. For a `?`, compare what comes back from the function in Appendix C.
