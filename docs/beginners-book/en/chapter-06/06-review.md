## Chapter 6 review — Time to change the books on the shelf

Two recommended books are now side by side on the little shelf at Hidamari Books. Starting tomorrow, Aki plans to choose a fresh set once a week. Let’s make a short note on what changes when we edit each spot, so Aki can ask another member of staff to help on a busy day.

### If you’re in charge of the shelf, where do you look?

| What you’re asked to do | First file to look in | What to look for |
|---|---|---|
| Bring the second book to the front | `src/pages/home.rs` | The order inside `vec!` |
| Fix one book’s price tag | `src/pages/home.rs` | `price` where you prepared that book |
| Put different quotation marks around every title | `src/components/book.html` | Both sides of `{title}` |
| Add a new field to every book | `src/components/book.rs` | The fields on `Book` |
| Change what goes around the whole list on the shelf | `src/pages/home/shelf.html` | Both sides of `{rows}` |
| Edit the sign for when there are no books | `src/pages/home/empty.html` | The words inside the paragraph |
| Change the heading over the shelf | `src/pages/home.html` | “Owner’s picks” |

If all you hear is “Fix the price tag,” you might hesitate. Are you changing the price of one book or the “¥” in front of every price? Even though it looks like one and the same price tag, you’ll be editing different places. When you can’t decide, ask whether the other books need the same change.

Here’s one more request from Aki. “Could you add ‘Please feel free to ask us for help’ to the sign for days when we’re choosing our next picks?” Which file should we open first?

We want to add those words to the sign for when we’ve taken all the books off the shelf. We can write them in `empty.html`. But right now there are two books on our local home page. If we open the page as usual, will we be able to read the words we just edited?

Here’s where it helps that we’ve already tried making a note of the two books and emptying the shelf for a moment. Looking over everything you usually see won’t tell you whether the sign for an empty day is right. After you change the display, recreate the day those words will appear on your computer. When you put both books back, check that the sign’s been put away, too. Let’s make sure we tell the other staff members that part as well.

### Follow one book

Take the price of *Rust for Beginners*. When we put it in `Book`, it’s the string `"2,800"`. Put that book at the front of the `Vec` and it’s the one `Markup::each` will pick the first time it uses `book.html`. A “¥” goes to the left of the price, and we have an item for one book.

Now that line goes into `rows` on the `Shelf` along with the line for the other book. Once it’s a list, it reaches `recommendations` on the home page. On a day with no books, we skip that path along the way and a paragraph made with `EmptyShelf` reaches the same place.

### Check your understanding

1. For required reading, there are always exactly two books per set. For recommendations, we put books out as they arrive. Which would you use to express the rule for the number of books in each case, an array or a `Vec`?
2. We’ve put the two books on the shelf in the order `[second, first]`. What index do we use to read the front book? Which book is there?
3. When we wanted to print the total number of books in the terminal after all the books, how did the `&` in `for book in &books` help?
4. When there are no books, we want a single paragraph outside the list. Why didn’t we keep the `<ul>` in `home.html`?
5. We’ve moved `Book` into a shared component. We can use `Book` but get an error just where we fill in `price`. Where do you look first?
6. To make the author’s name on *Introduction to Cloudflare* easier to read, someone’s asked you to move the price beside it down to the next line. If you’re making the same change for the other books, too, where should you edit?

### Answers and explanations

#### 1 A promise of two books

For required reading, an array of length 2 lets us write right into the type that both books are there. For recommendations, the count changes along the way. A `Vec` lets us add books later as they arrive.

#### 2 The front book changes

The index is 0. This time the front book is *Introduction to Cloudflare*, the one we had in `second`. The names `first` and `second` are the ones we used when we prepared the books. We set the order on the shelf when we lined them up.

#### 3 Who’ll look at the shelf afterward?

We borrowed one book at a time to read it, so we could come back and ask the original shelf `books.len()` afterward. Give the whole shelf away to the loop and we can’t ask that same shelf for its count later.

If all we want to report later is how many books we had before they went out, we could also make a note first with `let count = books.len();`. How we write it depends on what we want to keep in hand.

#### 4 Keep the sign from counting as a book

If the list tags stay on either side of the blank, any sign we give it will go inside the list. So we had `Shelf` make the outside of the list only when there were books and had `EmptyShelf` make a paragraph when it was empty.

#### 5 We can find the type but can’t write in the field

In `src/components/book.rs`, check for `pub` on `price` as well as the `pub` we put on the type. Whether we can use the type and whether we can specify its fields from outside are decided separately.

#### 6 Move all the prices down a line

In `src/components/book.html`, put a line break such as `<br>` before the price so the “¥” and `{price}` go to the next line together. Just starting a new line as you type in the HTML file won’t give you a separate line in the browser. This one template serves every book on the shelf. We don’t have to add a line break to each price where we prepare the books.

### Key terms

| First seen | Term | What we saw on the shelf |
|---|---|---|
| 6-1 | Function | A group of steps we named after `fn`. Call it and it does the work inside the braces. |
| 6-1 | `main` | The function where the work of preparing a book started in our local `shelf.rs` |
| 6-1 | `println!`, format string | We put the title and other values into `{}` in order and printed one line at a time |
| 6-1 | Executable | The `shelf` we got from `rustc shelf.rs`. We ran it with `./shelf`, specifying that it was in the current folder. |
| 6-2 | Array | With `[Book; 2]` we specified both the type for one book and the number of books |
| 6-2 | Index | Specified the position of a book on the shelf, starting at 0 for the front |
| 6-2 | `Vec`, `vec!` | `Vec<Book>` is the type for a sequence of books. We lined up actual books with `vec!`. |
| 6-2 | `mut`, `push` | We allowed changes with `mut` and added a book at the end with `push` |
| 6-2 | Method, `len` | We used `books.len()` to check how many books were on this shelf at the time |
| 6-3 | `for` | Read one book at a time from the front in the same format |
| 6-3 | Loop | We repeated the part inside the `for` braces for each book and kept the total line outside |
| 6-3 | Reference | The `&Book` we got one at a time from `&books`. We pointed to the book to read it without taking it off the shelf. |
| 6-4 | Pattern | Another way we referred to a template in this chapter. `book.html` is the pattern for one book. |
| 6-4 | `Markup` | The type for finished HTML we used for both an item for one book and the list for a whole shelf |
| 6-4 | `Markup::of` | We borrowed a book and made one item. We also used it to make the shelf and sign. |
| 6-5 | `Markup::each` | We gave it a sequence of books we’d picked and it joined the items for each book |
| 6-6 | Unit struct | With `EmptyShelf`, which has no fields, we prepared the same sign every time |
| 6-6 | `is_empty` | Asked whether the shelf was empty. Gives us `true` when it is. |
| 6-6 | `bool`, `true`, `false` | The type for an answer that can only be yes or no, and its two values |
| 6-6 | `if`, `else`, expression | We chose one of two things and put the result in `recommendations` |
| 6-7 | `mv` | The command we used to move `book.html` from `src/pages/home` to `src/components` |
| 6-7 | Module, `mod` | We used `mod` to add a group called `book` under the shared components |
| 6-7 | `pub` | Made `Book` and its three fields available from outside the module |
| 6-7 | `use` | Let us write just `Book` on the page for the type we’d moved to a shared location |
| 6-7 | Crate, `crate` | We followed the path to `Book` from the top of the unit we compile together |

### On to the next chapter

Change the order and the title, author, and price now move together. We’ve also moved the pattern for one book to a place other pages can use. What URL could we give someone now if they liked one book on the shelf and wanted to read about it again back home? What opens at `/` is the whole shelf with two books on it. If Aki changes the order tomorrow, the book they’re looking for might be somewhere else on the shelf. Next, we’ll make it possible to get to that one book even when the order changes.

Next up — Chapter 7 — Showing different pages at different URLs
