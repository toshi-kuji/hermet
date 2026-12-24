## Chapter 34 review — Recommending one book to two people

We passed along the same URL without handing over someone else’s cart with it. Tanaka and Suzuki opened the same product page, read the same description and price, and saved different quantities in their own carts.

If the URL alone determined everything on screen, both visitors could reach the same book, but their carts could not be told apart. Combining authenticated sessions with per-member database rows—and assigning the three questions from 1-8 (sharing, personalization, and in-browser state) to three separate layers (shared HTML, Gate Server Islands, and browser input fields)—prevented the data mix-up sketched in 1-8.

### Mapping features to source files and the three questions

The table below maps each store feature to its source files, implementation details, and corresponding question:

| What you want to know | Files to read | What to follow | Question involved |
|---|---|---|---|
| Which tables can we use? | `cloudflare.rs`, `src/manifest.rs` | Which of `DB` and `CATALOG` has `shared_d1`? | Sharing |
| Which book should we show? | `src/pages/book.rs` | `load` takes the number from the path and `find` reads one book. | Sharing |
| Who can write? | `src/members.rs`, `src/manifest.rs` | Member type after we verify the six digits, and `only_for` | Personalization |
| How many copies? | `src/pages/book.html`, `src/pages/cart.rs` | The quantity field, the two fields passed to `put`, and the member ID in the session | In the browser until submission, then personalization |
| Where do the name and cart count go? | `src/pages/book.html`, `src/pages/cart.rs` | The spot for `cart` and the result of `summary` | Personalization |
| Which description do we rebuild? | `src/pages/manage.rs` | The condition on `UPDATE` and the destination of `Purge::Page` | Sharing |

As the rightmost column shows, functions with different responsibilities can live in the same file. In `src/pages/cart.rs`, `put` writes a submitted quantity into the member’s database row, while `total` sums the member’s existing rows. Tracing where each value comes from and which layer it enters is more reliable than organizing solely by filename.

As a design exercise, consider a request from Aki to display the updated description inside `/cart` as well. Each cart row is rendered by `line.html` using values prepared in `cart::mine`. Although `book::find` already loads the full `Book` including its description, only the title and price are exposed outside `Book`. Implementing this change requires deciding both how to expose the description and whether multi-line descriptions belong in cart line items. Treat this as a design exercise only and leave the local store displaying descriptions on product pages alone.

### Check your understanding

1. On the same book page, Tanaka’s cart count is 2 and the quantity field says 1. Tanaka types 5 in the quantity field. If a friend opens the same address before Tanaka presses the button, will the friend’s cart go to five copies too?
2. Tanaka has two copies of *Rust for Beginners* in the cart. For that same product, Tanaka now enters a quantity of 3 and submits it. How many copies of this book will there be? Which setting decided that?
3. Suzuki pressed “Add to cart” while logged out, entered the six digits, and came back to the book page. Why isn’t the new count in the table?
4. Both people get a `HIT` at the same `/books/1`, yet the cart counts differ. What did we use in common, and what did we prepare each time?
5. We’ve decided to show only Aki the link to the edit page. Can we remove `only_for([EDITOR])` from the submission destination?
6. This time Aki wants to change just the price tag of book 1. Which table would we update and which cache entry would we purge to get the new price tag to both the product page and the cart?

### Answers and explanations

1. No. Before submission, `5` exists only in Tanaka’s browser (in-browser state). Even after submission, the server updates only the row belonging to the owner of the verified session.
2. Three copies. Because `ON CONFLICT` specifies `SET qty = excluded.qty`, the newly submitted quantity replaces the existing count rather than adding to the previous two.
3. The logged-out visitor was stopped at the form write boundary. Completing 6-digit authentication does not automatically replay the prior POST request; the member’s row is created only when they submit the quantity again after logging in.
4. The shared HTML containing the title, price, description, and quantity field was reused from cache. The member’s name and cart count were rendered per request at Gate by `cart::summary` using the session and rows from `cart::items`.
5. No. `/manage/save` is itself a write endpoint. Hiding the UI link does not stop someone who knows the URL from sending a direct POST request, so `only_for([EDITOR])` must remain on the form handler.
6. After adding an owner-only price-editing feature, update book 1 in `CATALOG`’s `books` table and purge `/books/1`. The cart details fetch the latest price via `book::find` on the next visit, and the home page list does not display prices. (Recording historical prices at checkout time is outside the scope of this store.)

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 34-1 | E-commerce (EC) | Buying and selling goods online |
| 34-1 | Payment processing | Finalizing a payment |
| 34-1 | Cart count | The number in “Cart (2)” at the top of the page, the sum of all the copies in the cart |
| 34-1 | Quantity | The number of copies you select in the product page field for the next submission |
| 34-2 | Screen transition | Moving from one screen to the next |
| 34-4 | Viewport | The area the browser uses to display a page |
| 34-4 | x | Here, the attribute giving the horizontal position of a rectangle’s left edge |
| 34-5 | type="number" | A setting that creates a numeric input field |
| 34-5 | min | The attribute giving the lower limit for input |
| 34-5 | max | The attribute giving the upper limit for input |
| 34-6 | Tuple | A way to group several values in a particular order |
| 34-7 | Slice | A view of all or part of a sequence of values in one continuous stretch |
| 34-7 | .login_url() | A method that gives you a login destination leading back to the original page, if available |
| 34-7 | .clone() | A method that keeps the original value and makes a copy in the way defined for that value |
| 34-7 | ctx.shared() | A method that lets a Server Island borrow the Shared for reading shared data |

### On to the next chapter

All verification in this chapter ran locally on `hermet dev` with fictional members and two books. Real email delivery, Cloudflare deployment, payments, inventory reservation, concurrent remote writes, and edge propagation times were outside our scope.

Even so, we established a repeatable troubleshooting order when an updated description still looks stale: query `CATALOG` in D1, inspect the Response body of a fresh request, and check the cache headers.

In this chapter, write access to descriptions was restricted to a single owner (`EDITOR`), Aki. In Chapter 35, we design and build a multi-contributor web service where multiple authors submit posts that everyone at the store can read.

Next up — Chapter 35 — Building a site where readers can contribute
