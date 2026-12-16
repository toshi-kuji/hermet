## Chapter 6 review — Time to change the books on the shelf

Hidamari Books’ home page now renders two recommended books with a structure clean enough for any staff member to update each week. Below is a quick reference mapping each update task to the file you edit.

### File lookup table by update task

| Task | Target file | What to edit |
|---|---|---|
| Move the second book to the front | `src/pages/home.rs` | Element order inside `vec!` |
| Fix one book’s price data | `src/pages/home.rs` | `price` field on that `Book` |
| Change quotation marks on all titles | `src/components/book.html` | Characters around `{title}` |
| Add a new field to every book | `src/components/book.rs` | Field definitions on `Book` |
| Change the outer list wrapper | `src/pages/home/shelf.html` | Markup around `{rows}` |
| Edit the empty-state notice | `src/pages/home/empty.html` | Text inside `<p>` |
| Change the section heading | `src/pages/home.html` | `<h2>` text |

When asked to “fix the price tag,” decide whether the change applies to one book (`home.rs`) or to every book’s currency formatting (`book.html`).

When editing `empty.html`, viewing the normal two-book page does not verify your change. Temporarily switch to `let books: Vec<Book> = vec![];` to check the empty state, then restore the two books and confirm the notice disappears.

### Data flow from Book to rendered HTML

1. Construct `Book` instances (`price: String::from("2,800")`, etc.) in `home.rs` and store them in `Vec<Book>`.
2. When `books.is_empty()` is `false`, `Markup::each(books)` renders each item through `src/components/book.html` and joins the `<li>...</li>` elements.
3. Pass the joined rows into `Shelf.rows` and call `Markup::of(&Shelf { rows })` to wrap them in `<ul>...</ul>` (`shelf.html`) for `HomeView.recommendations`.
4. When `books.is_empty()` is `true`, call `Markup::of(&EmptyShelf)` to render the `<p>` in `empty.html` into the same `recommendations` field.

### Check your understanding

1. Should you model “required reading (always exactly two books)” and “recommendations (added as books arrive)” with an array or a `Vec`?
2. Given `let books = vec![second, first];`, what is the index of the first element, and which book is stored there?
3. When printing `books.len()` after looping through all books in the terminal, why did `for book in &books` need `&`?
4. Why did we remove `<ul>{recommendations}</ul>` from `home.html` when adding the empty-state `<p>` paragraph?
5. After moving `Book` to `src/components/book.rs`, `Book` itself is found, but setting `price` triggers a compiler error. Where should you check first?
6. To move the price onto a new line below the author for every book, which file and markup should you edit?

### Answers and explanations

#### 1 Fixed-length array vs. variable-length Vec

Use a length-2 array (`[Book; 2]`) for required reading to enforce the exact count in the type, and `Vec<Book>` for recommendations so items can be added or removed dynamically.

#### 2 Index 0 and element order

The index is `0`, holding `second` (*Introduction to Cloudflare*). Position is determined by the order inside `vec!`, not by variable names like `first` and `second`.

#### 3 Borrowed iteration preserves ownership

`&books` borrows each element (`&Book`), leaving ownership with `books` so `books.len()` can be called after the loop. If you use an owning loop (`for book in books`), capture `let count = books.len();` beforehand.

#### 4 Avoiding an empty <ul> wrapper

Leaving `<ul>` in `home.html` would force the empty-state `<p>` inside `<ul>`. Moving `<ul>` into `Shelf` (`shelf.html`) and returning `<p>` via `EmptyShelf` (`empty.html`) keeps the HTML semantically valid in both states.

#### 5 Check pub visibility on the field

Inspect `src/components/book.rs` to verify that `pub price: String,` has `pub` in addition to `pub struct Book`. Struct visibility and field visibility are controlled separately in Rust.

#### 6 Edit the shared book.html template

Insert `<br>` right before `¥{price}` in `src/components/book.html` (a plain newline in HTML source does not create a visual line break). Editing the shared template once updates every book automatically.

### Key terms

| First seen | Term | Summary |
|---|---|---|
| 6-1 | Function | A named block of code declared with `fn` |
| 6-1 | `main` | Entry-point function of a standalone Rust program |
| 6-1 | `println!`, format string | Macro and `{}` template string for printing formatted lines |
| 6-1 | Executable | Compiled binary (`shelf`) built by `rustc shelf.rs` and run with `./shelf` |
| 6-2 | Array | Fixed-length collection whose size is part of its type (`[Book; 2]`) |
| 6-2 | Index | Zero-based position number for accessing a sequence element |
| 6-2 | `Vec`, `vec!` | Growable collection type (`Vec<Book>`) and its construction macro |
| 6-2 | `mut`, `push` | Keyword enabling mutation and method appending to a `Vec` |
| 6-2 | Method, `len` | Function called on a value via dot notation; `len()` returns element count |
| 6-3 | `for` | Syntax for iterating over elements of a collection |
| 6-3 | Loop | Repeated execution of a `for` block |
| 6-3 | Reference | Non-owning pointer (`&Book`, etc.) used to read a value |
| 6-4 | `Markup` | Hermet type representing pre-rendered HTML from a template |
| 6-4 | `Markup::of` | Renders one borrowed template struct into `Markup` |
| 6-5 | `Markup::each` | Renders and concatenates a collection of template structs into `Markup` |
| 6-6 | Unit struct | A struct with no fields (`struct EmptyShelf;`) |
| 6-6 | `is_empty` | Method returning whether a collection has zero elements |
| 6-6 | `bool`, `true`, `false` | Boolean type and its two values |
| 6-6 | `if`, `else`, expression | Conditional expression returning a value (omit trailing semicolons in branches) |
| 6-7 | `mv` | Shell command to move or rename files |
| 6-7 | Module, `mod` | Code organization unit and declaration registering a submodule |
| 6-7 | `pub` | Visibility modifier exposing a module, struct, or field externally |
| 6-7 | `use` | Declaration importing a path into the current scope |
| 6-7 | Crate, `crate` | Rust’s compilation unit and keyword referencing its root |

### On to the next chapter

We now have a variable-length list page and a reusable `Book` component. Currently `/` displays the entire shelf, so there is no stable URL for an individual book if the list order changes. In the next chapter, we implement URL routing to serve a dedicated page for each book.

Next up — Chapter 7 — Showing different pages at different URLs
