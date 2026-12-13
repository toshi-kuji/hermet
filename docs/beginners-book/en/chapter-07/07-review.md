## Chapter 7 review — The morning the picks changed places

With the weekend reading group coming up, Aki decides to put *Introduction to Cloudflare* first. That morning, with just the order on the shelf changed, our customer opens the `/books/1` they wrote down. Which book will they see?

### Update the note for the staff

Before we switch the books around, let’s take out the note we made for the staff in the Chapter 6 review. For both “Bring the second book to the front” and “Fix one book’s price tag,” we said to look in `src/pages/home.rs`. Now that we’ve moved the work of preparing the books into `all_books`, those two lines are out of date. Let’s rewrite the note and add a few lines for the new page for a single book.

| What you’re asked to do | First file to look in | What to look for |
|---|---|---|
| Bring the second book to the front | `src/components/book.rs` | The order inside `vec!` at the end of `all_books` |
| Fix one book’s price tag | `src/components/book.rs` | `price` where you prepared that book in `all_books` |
| Edit the note that goes with one book | `src/components/book.rs` | That book’s `note` |
| Change how the page for a single book looks | `src/pages/detail.html` | The heading or the “A note from the owner” line |
| Add a new book | `src/components/book.rs` | Add one book to `all_books` and give it a number you’ve never used before |
| Change the heading over the shelf | `src/pages/home.html` | “Owner’s picks” |

That “number you’ve never used before” in the second-to-last row is a rule we agreed on in 7-1 when we thought about bookmarks. Even if we’ve taken a book off the shelf and its number is free, we won’t give it to a new book.

Let’s try the first line of the note. Open `src/components/book.rs`, change `vec![first, second]` at the end of `all_books` to `vec![second, first]`, and save. Swap just the two names inside the square brackets. If you stopped the server, run `hermet dev` in `bookshop/hidamari` and wait for `Ready:`. If you left it running, wait for it to switch over to the new bookstore after you save. Then open the home page and `/books/1`.

### A customer who wrote down the address

Someone who opens `/books/1` directly skips the home page. The request path matches `/books/{id}`. That calls `detail::load`, and in the `params` it receives, there’s a `"1"` under the name `id`.

When `find` starts at the front of the new shelf, the first book it comes to is number 2, *Introduction to Cloudflare*. That doesn’t match number 1, so it picks up the next book. There’s number 1. The heading on the page still says *Rust for Beginners*.

### A customer who started at the new shelf

Meanwhile, someone visiting the store for the first time this morning chooses *Introduction to Cloudflare*, the first book on the shelf. In the link on its title is `/books/2`, the path `detail_link` made from that book’s number.

Even though the customer clicked the first book, nowhere along the way do we send the index 0 that would mean “first.” We have two books on our local shelf, but what someone takes home from the store is the address of one book. Whichever way they arrive, if the number in that address is the same, they can open the same book.

### Before we hand out the bookmarks

There’s one more thing Aki wants to check before writing on the back of the bookmarks. “Will people see the same note whether they click the title or come here from the bookmark?”

Suppose our second customer clicks “Back to our picks” again and opens *Rust for Beginners*, now second on the shelf. As soon as they click the title, `/books/1` appears in the address bar. Here their path meets that of the customer who followed the bookmark. The order in which `find` checks the books is the same, and so are the words in the chosen book’s `note`.

“For anyone writing their first program.”

We’ve read through a lot of places on the way from the browser to the shelf and back again to reach that one short note. All the customer needs to copy is a single line, the URL. The next time Aki wants to change those words, there’ll be no need to worry about the bookmarks already in customers’ hands.

We switched the two books around to follow these paths. When you’re done checking, change `vec![second, first]` back to `vec![first, second]` and save so you’ll have number 1 followed by number 2 in your practice files. Even after we put the shelf back in order, `/books/1` and `/books/2` will still open the same books for our two customers.

So far we’ve only run the bookstore on our own computer. We’ve held off on publishing it since Chapter 4, so we can’t put the local address that starts with `127.0.0.1` on a bookmark. We’ll have a URL we can print on bookmarks and hand out to people the day we publish the bookstore. Even then, the `/books/1` part of the URL, the path, will be the same one we just checked locally.

### Check your understanding

1. If we change the 2 in `/books/2` to 3, do we choose a different route? What changes once we’ve chosen the route?
2. Why can’t we reach *Rust for Beginners* by opening `/books/01`?
3. Both `/books/3` and `/books/1/2` return a 404. Which one gets as far as `find`?
4. If we returned `None` from `find` as soon as the first book’s number didn’t match, which book would we no longer be able to open?
5. Can `load` return `Ok(None)` after `params.require("id")?` successfully reads the number? If `require` fails, do we get to `match`?
6. You clicked *Introduction to Cloudflare* on the shelf and saw *Rust for Beginners* instead. Opening `/books/2` directly shows *Introduction to Cloudflare*. Where would you start looking?

### Answers and explanations

1. Both match the same `/books/{id}`. Only the value of `id` changes from `"2"` to `"3"`, so we look for a different book.
2. The label for that book on the shelf says `"1"`. As a string, that’s different from `"01"`.
3. With `/books/3` we look for the book and return `Ok(None)` when we can’t find it. The shape of `/books/1/2` doesn’t match, so we never get as far as calling this `load`.
4. The second book, *Introduction to Cloudflare*. We can stop looking when we’ve found a match or checked all the way to the end of the shelf.
5. For example, we can read the number 3 just fine, but we can’t find a book with that number. That’s when we get `Ok(None)`. If reading the number fails, we return an error at the `?` and never get to `match`.
6. First look at the address bar when you click the title. If you reach `/books/1`, go back to the list and check the number you use for the second book’s `url`. Knowing that opening the page directly gives you the right book helps narrow down where to look.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 7-1 | Routing, route | Routing chooses which code handles `/books/2`. A route pairs a path pattern with the code that handles it. |
| 7-2 | `load` | Prepares the values for displaying a page and hands them to Hermet. |
| 7-2 | Argument, return value | The number we pass to `find` is an argument. The result telling us whether we found a book is the return value. |
| 7-2 | `.until_deploy()` | Lets us reuse a cached page made in response to a request until the next deployment. |
| 7-4 | Segment | One part of a path separated by slashes (`/`). The `15` in `/books/15` is one segment. |
| 7-4 | Path parameter | A part we name to receive a value from the path. Here it’s `{id}`. |
| 7-5 | `RouteParams`, `require` | The type that holds the name and value pairs we get from the path. `require` returns an error if the name we specify is missing. |
| 7-6 | `Option`, `Some`, `None` | Tell us whether we have a value. We get `Some(book)` if the book is there and `None` if it isn’t. |
| 7-6 | Two equal signs (`==`) | Compare `book.id` with the number we’re looking for to see if they’re equal. |
| 7-6 | `return` | When we find a book, we return a value and end the function right there. |
| 7-6 | `Result`, `Ok`, `Err` | `Ok` holds the value on success. `Err` holds the reason for a failure. |
| 7-7 | Braces in `use` | Let us bring in names that share part of a path together, as in `use hermet::{Result, RouteParams};`. |
| 7-7 | `async` | Marks a function written so the caller can wait for it to finish. Here we put it on `load`. |
| 7-7 | `?` | Takes the value out of a successful `Result` or returns the error from the function right there on failure. |
| 7-7 | `match` | Lets us write separate steps for `Some` and `None` depending on the form of the return value from `find`. |
| 7-8 | 500 | A status code that tells us a problem on the server kept it from continuing. |
| 7-8 | `Url`, `Url::local` | A type that holds a URL checked for a form we can use for things like link destinations. `Url::local` checks a path within the same site. |
| 7-8 | `format!` | Puts a number into a format string to make a `String` such as `/books/2`. |
| 7-8 | `expect` | Takes the value out of `Some` or stops the work with the message we specify for `None`. |

### On to the next chapter

We’ve settled on the line to put on the back of the bookmark. On the front there’s a picture Aki drew. Our customer gets to take home more than a single line with a URL.

Someone who goes straight to *Rust for Beginners* from that line can follow “Back to our picks” if they want to see the other books. But they’ve yet to see the heading “Hidamari Books” on the home page. The page for one book comes through the same `.layout(layout)` as the home page, but the only place we’ve written the store’s name is in the home page template. It looks like we could put the store’s name and the information we always want at the top and bottom outside the individual page templates.

In the next chapter we’ll leave the bookstore as it is for a while and make a little portfolio of the pictures Aki drew for the store. Let’s start with the parts the pages share so that wherever someone comes in, they can tell the works are by the same artist.

Next up — Chapter 8 — Designing a consistent site
