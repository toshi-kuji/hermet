## Chapter 34 review — Recommending one book to two people

We passed along the same address without handing over someone else’s basket with it. Tanaka and Suzuki opened the same book, read the same description, and saw the same price. Then they put different numbers of copies in their baskets.

What if the address alone determined everything you could see on that first page? We could bring both people to the same book, but we couldn’t tell their baskets apart. We got another clue from a session that identified the visitor and a table with separate rows for each person.

In 34-10 we used this bookstore to answer all three questions from 1-8 together. What’s shared, what varies per request, and what happens in the browser? We put the description and price tag on the same page for everyone, got the name and cart count using each person’s session, and kept the quantity in the browser until submission. Giving those three answers three separate places kept the mishap we drew on paper in 1-8 from happening.

### If you built it again, where would you look first?

| What you want to know | Files to read | What to follow | Question involved |
|---|---|---|---|
| Which tables can we use? | `cloudflare.rs`, `src/manifest.rs` | Which of `DB` and `CATALOG` has `shared_d1`? | Sharing |
| Which book should we show? | `src/pages/book.rs` | `load` takes the number from the path and `find` reads one book. | Sharing |
| Who can write? | `src/members.rs`, `src/manifest.rs` | Member type after we verify the six digits, and `only_for` | Personalization |
| How many copies? | `src/pages/book.html`, `src/pages/cart.rs` | The quantity field, the two fields passed to `put`, and the member ID in the session | In the browser until submission, then personalization |
| Where do the name and cart count go? | `src/pages/book.html`, `src/pages/cart.rs` | The spot for `cart` and the result of `summary` | Personalization |
| Which description do we rebuild? | `src/pages/manage.rs` | The condition on `UPDATE` and the destination of `Purge::Page` | Sharing |

The rightmost column shows how lines that answer different questions can sit together in one file. In `cart.rs` we have both `put`, which takes a quantity, and `total`, which works out the cart count. One turns the submitted quantity into a record for that person. The other reads that person’s records. You’re less likely to get lost if you use the values each part receives and where they come from as your guide, even within a single file.

Let’s take just one more request. Aki says, “I’d like people to be able to read the new description inside the cart, too.” Where would you start looking?

One line of the cart lives in `line.html`, and we prepare the values for it in `mine`. Here `find` already retrieves a whole book, description included. But the only fields we made directly available outside `Book` were the title and price. Where should we make it possible to pass the description? Do we really need several lines of explanation in the cart details? You can see why even a request to show something in one more place takes you back and forth between the actual screen and the source.

Just think through the design here. Leave the local bookstore as it is, with the description available only on the product page.

### Check your understanding

1. On the same book page, Tanaka’s cart count is 2 and the quantity field says 1. Tanaka types 5 in the quantity field. If a friend opens the same address before Tanaka presses the button, will the friend’s cart go to five copies too?
2. Tanaka has two copies of *Rust for Beginners* in the cart. For that same product, Tanaka now enters a quantity of 3 and submits it. How many copies of this book will there be? Which setting decided that?
3. Suzuki pressed “Add to cart” while signed out, entered the six digits, and came back to the book page. Why isn’t the new count in the table?
4. Both people get a `HIT` at the same `/books/1`, yet the cart counts differ. What did we use in common, and what did we prepare each time?
5. We’ve decided to show only Aki the link to the edit page. Can we remove `only_for([EDITOR])` from the submission destination?
6. This time Aki wants to change just the price tag of book 1. Which table would we update and which cache entry would we purge to get the new price tag to both the product page and the cart?

### Answers and explanations

1. The friend’s cart won’t change. Before submission the 5 lives only in Tanaka’s browser. That’s a yes to the browser question. Even after submission, the bookstore changes the row belonging to the owner of the verified session.
2. Three copies. We specified `SET qty = excluded.qty` for `ON CONFLICT`, so we replace the count with the newly requested one. We don’t add the previous two.
3. We stopped the signed-out visitor at the entrance to the write. Verifying the six digits doesn’t automatically repeat the previous submission. We can create the member’s row once they come back, choose a quantity again, and ask for it.
4. We shared a page containing the title, price tag, description, and quantity field. For the name and cart count, `summary` used that person’s session and the rows from `items` to prepare a separate line at Gate.
5. No. The destination itself is a route that accepts writes. Even with a hidden link, someone who knows the path can submit a request. Wherever we put the link, we check whether the person can edit when we receive the form.
6. In the current store we’d first need to give the owner a separate way to change a price tag. We’d update book 1 in `books` in `CATALOG` and purge `/books/1`. The cart details will use `find` to fetch the price tag the next time someone opens the cart. Remember, we left prices off the book list. Keeping the price at the time of a confirmed order is outside the scope of this store.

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
| 34-7 | .login_url() | A method that gives you a sign-in destination leading back to the original page, if available |
| 34-7 | .clone() | A method that keeps the original value and makes a copy in the way defined for that value |
| 34-7 | GetDeps::shared | A method that gives you a Shared for reading shared data |

### On to the next chapter

What we tried locally was a store with fictional members and two books. We didn’t deliver email to real people or deploy to Cloudflare. We didn’t take payments or reserve stock, test simultaneous writes from different places, or measure how long updates take to reach distant locations.

Still, you can probably tell someone where to look if Aki revised a description and the old wording was still visible. Read the text in the catalog. Read the body received on the next request. Check the cache headers. Write down the steps in the order you tried them and the next time this happens at the store, someone else can avoid getting stuck in the same place.

In this chapter only one person could rewrite descriptions, Aki, the owner. In the next chapter we’ll have more than one writer. Some people work at Hidamari Books on different days of the week. If we want anyone who’s noticed something useful to write it down and everyone at the store to be able to look it up later, who should we let do what?

Next up — Chapter 35 — Building a site where readers can contribute
