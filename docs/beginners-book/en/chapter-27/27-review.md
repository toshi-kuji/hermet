## Chapter 27 review — Same book, separate stars

At the start of this chapter, Suzuki saw a star next to a book title without having clicked anything. Having built per-member shelves, you can now distinguish “two members starring the same book” (stored as separate rows) from “another member’s star leaking” (a bug from mixing personal data into shared HTML or omitting `WHERE`). In 27-6 we compared raw responses for both members to verify neither bug occurred.

### Summary of member-book linking design

| What we want to do | What the bookstore checks |
|---|---|
| Open the shelf page | Is this visitor a `MEMBER`? |
| Add a star | Add a row if there’s no pair yet for the member in the session and the chosen book |
| Read the shelf | Retrieve only rows for the member in the session |
| Show the shelf on the page | Put the rows we read in the visitor’s own island, `mine`, keeping them out of shared HTML |
| Remove a star | Remove only the row matching both the member in the session and the chosen book |
| Welcome the same visitor back | Once we’ve checked the one-time code, can we identify the same person in the members table? |

Each row in `favorites` uses `user.id` tied to the member record rather than a session ID (which changes on re-login). The `/shelf` page maps to the three questions from 1-8:

- **Sharing question (yes)**: Descriptions and buttons → Shared Renderer’s shared HTML (`shelf.html`).
- **Personalization question (yes)**: Email address and starred titles → Server Island (`mine`) where Gate reads the member’s own rows.
- **In-browser question (yes)**: Instant color change on click → Client Island (deferred in favor of persistence).

### Check your understanding

1. Tanaka and Suzuki both star book 1. What happens if `book_id` alone is the primary key?
2. The table has two columns, `member_id` and `book_id`. The browser sent only `book_id` when the reader clicked the button. Where do you get the other value?
3. Tanaka has starred books 1 and 2, and Suzuki has starred book 2. When Tanaka clicks “Unstar book 2,” who will have a problem if the only condition in `DELETE` is the book number?
4. If you read and send all members’ stars and then use JavaScript to list just the visitor’s own stars on the page, have you kept other people’s stars private?
5. Suzuki opens the shelf after Tanaka. Both responses show a `HIT` and contain the title *Rust for Beginners*. Is that enough to say Tanaka’s star also appeared for Suzuki?
6. If you sign out and then sign in from another browser with the same address, will you find your stars? Which records need to survive?
7. Someone asks, “Could the star turn yellow as soon as I click it?” If you build just that, will that also give Tanaka what the reader wanted to see that evening? Answer in terms of the three questions.

### Answers and explanations

1. The second member cannot star the same book because `book_id` collides. A composite primary key `(member_id, book_id)` distinguishes both members’ stars while preventing duplicate rows for the same member.
2. Read `user.id` from the authenticated session. Any member ID sent in a form field can be tampered with, so only the server-side session is trusted.
3. Suzuki’s row for book 2 is deleted too. Conversely, filtering only by `member_id` would delete Tanaka’s book 1. Always combine both conditions with `WHERE member_id = ?1 AND book_id = ?2`.
4. No. All members’ data still arrives in the raw HTTP `Response`. Filter on the server with `WHERE member_id = ?1` so only the signed-in member’s rows leave D1.
5. No. The title also appears in the shared HTML descriptions, and `HIT` only reflects reuse of that shared HTML cache. Check the starred titles and owner address inside `<hermet-patch for="mine">` (having the two members star different books makes this unambiguous).
6. Yes. As long as the member row in `members` and the `favorites` rows for that `user.id` remain, a new session retrieves them (old one-time codes and cookies are not needed).
7. No. Instant color change falls under the in-browser question (Client Island) and resets on reload or on another device. Cross-device persistence requires answering yes to the personalization question: storing ownership in D1 and loading only that member’s rows in a Server Island.

### Key terms

| First seen | Term | Memory aid |
|---|---|---|
| 27-2 | Composite primary key | A primary key made up of several columns |
| 27-3 | Reject::Login | A response saying you need to sign in before we can accept this action (401) |
| 27-4 | usize | An unsigned integer type whose size depends on the target platform, used for values like the length of a Vec |
| 27-4 | Markup::empty() | A function that makes a Markup with no contents |
| 27-4 | .all() | Here, a method that runs SQL and gets all matching rows together |
| 27-4 | .results() | A method that extracts rows from a D1 result as a sequence of values of a Rust type |

### Where Volume 2 stands

This chapter fulfills the Chapter 14 goal of answering the personalization question from Chapter 1 by building per-member shelves. It brings together all three pillars of Volume 2 on a single page:

- **Chapters 14–17 (Input handling)**: Form submission, validation, and email notifications.
- **Chapters 18–23 (Persistence)**: Reading and writing D1, KV, and R2.
- **Chapters 24–26 (Authentication & authorization)**: One-time-code sign-in and role-based access control.
- **Chapter 27 (Integration)**: Receiving `book_id` from a form, combining it with `user.id` from the session to persist in D1, and rendering only that member’s rows in a Server Island.

This also satisfies the Chapter 13 requirement of accessing personal selections from another device.

### On to the next chapter

Suzuki asks Aki, “Can I take this favorites shelf home as a file?” Next, we implement a CSV download of each member’s own favorites list. To close Volume 2, we verify that download responses never leak another member’s rows and handle caching and security precautions properly.

Next up — Chapter 28 — Downloading files
