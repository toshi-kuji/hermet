## Chapter 27 review — Same book, separate stars

At the beginning of this chapter, Suzuki saw a star next to the same book title without ever clicking the button. Now that we’ve built two shelves, you can explain the difference between two people starring the same book and one person’s star showing up for someone else. In the first case, the table keeps separate rows for the two people. The second means we’ve made a mistake, either reading someone else’s rows or drawing a star in shared HTML. In 27-6 we compared the two responses side by side to check that neither mistake had happened.

### Where we paired a book with a member

| What we want to do | What the bookstore checks |
|---|---|
| Open the shelf page | Is this visitor a `MEMBER`? |
| Add a star | Add a row if there’s no pair yet for the member in the session and the chosen book |
| Read the shelf | Retrieve only rows for the member in the session |
| Show the shelf on the page | Put the rows we read in the visitor’s own island, `mine`, keeping them out of shared HTML |
| Remove a star | Remove only the row matching both the member in the session and the chosen book |
| Welcome the same visitor back | Once we’ve checked the one-time code, can we identify the same person in the members table? |

For each row in `favorites`, we used the member’s `user.id` from the session. The session ID changes when you sign in again. We could read the same member ID from the new session, so Tanaka could come back to the same shelf.

We used the three questions from 1-8 to put the shelf page together. Descriptions and buttons get a yes to the sharing question, so they went in Renderer’s shared HTML. The address and starred titles get a yes to the personalization question, so they went in a Server Island where Gate reads the visitor’s own rows. A star that changes color the moment you click it gets a yes to the in-browser question, but the change disappears on reload, so we left it out of this chapter.

### Check your understanding

1. Tanaka and Suzuki both star book 1. What happens if `book_id` alone is the primary key?
2. The table has two columns, `member_id` and `book_id`. The browser sent only `book_id` when the reader clicked the button. Where do you get the other value?
3. Tanaka has starred books 1 and 2, and Suzuki has starred book 2. When Tanaka clicks “Unstar book 2,” who will have a problem if the only condition in `DELETE` is the book number?
4. If you read and send all members’ stars and then use JavaScript to list just the visitor’s own stars on the page, have you kept other people’s stars private?
5. Suzuki opens the shelf after Tanaka. Both responses show a `HIT` and contain the title *Rust for Beginners*. Is that enough to say Tanaka’s star also appeared for Suzuki?
6. If you sign out and then sign in from another browser with the same address, will you find your stars? Which records need to survive?
7. Someone asks, “Could the star turn yellow as soon as I click it?” If you build just that, will that also give Tanaka what the reader wanted to see that evening? Answer in terms of the three questions.

### Answers and explanations

1. The second reader can’t add a star for the same book because the book number would be a duplicate. Pairing the member and book lets us distinguish the two readers’ stars for book 1 and keep just one row when Tanaka picks book 1 twice.
2. Get `user.id` from the session for the person verified with a one-time code. Even if someone sends a number in another form field, there’s nowhere in this store that uses it as a member ID.
3. Suzuki’s row for book 2 disappears, too. Conversely, checking just the member would also remove Tanaka’s book 1. Join the two conditions with `AND`.
4. The browser already has everyone else’s stars. Open Response and you can read what came in before JavaScript put the list together. In this example we select only the visitor’s rows when we read the table.
5. We can’t tell yet. The title also appears in the shared HTML with the descriptions and buttons. A `HIT` tells us only that we could use a copy of that shared HTML. Compare the titles that arrived with stars inside `hermet-patch` against the shelf’s owner. Both people could like the same book, so start by choosing a different book for each to make the difference clear.
6. If the same member row exists and the stars with that member ID are still there, you can find them from the new session. You don’t have to keep the old one-time code or the old cookie to use again.
7. No. Changing color on the spot is a yes to the in-browser question. You could build that in a Client Island. But a change made entirely in the browser resets on reload. To see the star on a different computer that evening, answer yes to the personalization question, let the bookstore remember whose star it is, and read only that person’s stars in the island. You can add the color change on top of that.

### Key terms

| First seen | Term | Memory aid |
|---|---|---|
| 27-2 | Composite primary key | A primary key made up of several columns |
| 27-3 | Reject::Login | A response saying you need to sign in before we can accept this action (401) |
| 27-4 | usize | An unsigned integer type whose size depends on the target platform, used for values like the length of a Vec |
| 27-4 | Markup::empty() | A function that makes a Markup with no contents |
| 27-4 | .all() | Here, a method that runs SQL and gets all matching rows together |
| 27-4 | .results() | A method that extracts rows from a D1 result as a sequence of values of a Rust type |

### A promise kept from Volume 2

We made a couple of promises at the start of Chapter 14. By the end of this volume, you’d check for yourself whether two members could use the same store and keep their private records separate. And in Chapter 27 we’d revisit the personalization question from Chapter 1 as we built a shelf for each member. We’ve kept that second promise here.

Looking back, we got here in three stages. In Chapters 14 through 17, we took input from customers. We started with a contact form, then added a confirmation page before submission, a book search, and an email notification for the owner. In Chapters 18 through 23, we stored what we received and the store’s own information in D1, KV, and R2, and showed changes on the page. In Chapters 24 through 26, we checked who’d come to visit and built an entrance only members could use. This chapter brought all three together on a single page. We took a book number from a button, paired it with the member from a verified session, saved the pair in D1, and read only that member’s rows into an island. Then we put two screens side by side to check that nothing got mixed up.

We can also answer the reading group organizer’s third wish from Chapter 13. “I’d like to pick things out at the store and read them on a different device when I get home.” Check who it is, save the records under that person’s ID, and read back only their records. It works the same way for book counts and stars.

So far, though, our checks have gone only as far as the page you see in the browser. We still have one chapter left in this volume.

### On to the next chapter

As they finished tidying up, Suzuki thought of the one book on the shelf and turned to Aki.

“Can I take this shelf home?”

When Tanaka and Suzuki opened their favorites shelves at the store, it was handy for both of them to have descriptions of both books. But when someone wants to take a shelf home, what should we hand over? The descriptions of both books? Or the one book with a star?

The bookstore already knows how to retrieve just the books that person picked. Next we’ll turn the shelf you see in the browser into a file you can keep. Could someone else’s rows slip into the file? At the end of this volume we’ll compare what each reader gets one more time.

Next up — Chapter 28 — Downloading files
