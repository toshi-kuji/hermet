## Chapter 28 review — A book to keep after leaving the store

At the station bookstore, Tanaka opens the saved CSV and sees these two lines:

```text
book_id,title
1,"はじめてのRust"
```

No member ID or one-time code is present—only the `book_id` and `title` needed to find the book.

### End-to-end flow from CSV generation to download

1. **Access control (Gate)**: `/shelf.csv` (`only_for([MEMBER], ...)`) rejects cross-site requests via `Sec-Fetch-Site` (403), blocks unauthenticated requests (401), and blocks non-`MEMBER` roles (403).
2. **Per-member query (D1)**: Binds the verified `session.user.id` to `WHERE member_id = ?1 ORDER BY book_id` to fetch only that member’s `book_id` rows.
3. **CSV formatting and CSV injection mitigation (`src/csv.rs`)**: Replaces titles starting with formula symbols (`=`, `+`, `-`, `@`, etc.) or control characters (`\t`, `\r`, `\n`) with `（書名省略）`, escapes internal `"` as `""`, quotes the field, and appends CRLF (`\r\n`).
4. **Response delivery**: `File::bytes(FileKind::Csv, ...).download_as("shelf.csv")` sends `Cache-Control: private, no-store` and `Content-Disposition: attachment`.

### Snapshot nature of downloaded files

A downloaded CSV is a point-in-time snapshot; later edits to the shelf do not alter files already saved. Likewise, `no-store` prevents HTTP caching but does not delete files saved to disk on logout, making it essential to export only the minimum necessary columns.

### Check your understanding

1. The title is `赤,青と"白"`. When you enclose it in quotes in CSV, why are there three double quotes after `白`?
2. Both Tanaka and Suzuki got through `.only_for([MEMBER])` at the file endpoint. How could we give them different tables?
3. One person received a CSV listing no books. Another received status code 401. How did the bookstore’s checks differ for those two people?
4. Why did we check the leading symbol even after putting quotes around the whole title field?
5. When we checked the two readers’ files, we emptied just one shelf. What would we miss if we only compared the two book counts at the start?
6. Tanaka could still read the sheet from the bookstore after logging out. Did `no-store` fail?
7. Tanaka posts the URL for `/shelf.csv` on a chat page open in a browser. What comes back when Suzuki, who’s logged in, clicks it? Compare that with Suzuki typing the same URL into the address bar.

### Answers and explanations

#### 1 Where the three marks come from

The literal `"` inside the title is doubled to `""` (two quotes), and the closing field quote adds a third `"`, resulting in `"""` at the end (`"赤,青と""白"""`).

#### 2 Same entrance, different shelves

`.only_for([MEMBER])` checks only entrance authorization; row isolation is performed inside the handler by binding `session.user.id` to `WHERE member_id = ?1`.

#### 3 Zero books and 401

The member receiving a header-only CSV (200) passed authentication and `MEMBER` authorization and had zero matching rows in D1. The 401 visitor failed authentication before the handler ran, so the shelf was never queried.

#### 4 After the quotes come off

Spreadsheet parsers strip the outer double quotes when extracting a cell, leaving a leading `=` exposed to formula evaluation. Checking leading characters and omitting risky titles mitigates this risk.

#### 5 Why change just one side?

When both members have one book, counts still match even if their files are swapped. Inspecting book IDs and titles, then emptying one shelf and re-downloading both, proves one member’s edit does not affect the other.

#### 6 A sheet you can read after logging out

`no-store` prevents HTTP cache storage for subsequent requests—verified by receiving 401 on `/shelf.csv` after logout. Managing or deleting files already saved locally is the user’s responsibility.

#### 7 Where the link was posted

Clicking a link from an external chat sends `Sec-Fetch-Site: cross-site`, returning 403 even while Suzuki is logged in (the handler never runs). Typing the URL in the address bar sends `Sec-Fetch-Site: none`, returning Suzuki’s own CSV with book 2. Neither leaks Tanaka’s shelf.

### Key terms

| First seen | Term | Memory aid |
|---|---|---|
| 28-1 | CSV | A text format for tables that separates columns with commas |
| 28-1 | Header row | The row at the top of a table with the column names |
| 28-2 | `\r` | Rust’s notation for the character traditionally used to return to the start of a line |
| 28-2 | CRLF | A line ending made up of a carriage return followed by a line feed |
| 28-2 | `\"` | How to write one double quote inside a Rust string |
| 28-2 | replace | A method that makes a new String with every match replaced by the specified string |
| 28-2 | push_str | A method that appends a borrowed string to a String |
| 28-2 | print! | A macro that displays something without adding a line break at the end |
| 28-3 | Download | Here, saving a file you receive from the server on your computer |
| 28-3 | into_bytes | A method that turns a String into its sequence of UTF-8 bytes and hands them over |
| 28-3 | File::bytes | A function that prepares a file to return from a type and a sequence of bytes |
| 28-3 | download_as | A method for suggesting a name to use when saving a file |
| 28-3 | only_for([MEMBER], ...) | Wraps the path of `Api::get` so that only visitors whose session and role were checked reach the handler |
| 28-3 | context::LoggedInApiGet | Type of the context received by the handler of a GET API that only logged-in members can call |
| 28-3 | BOM | A three-byte marker at the start of a file indicating it’s written in UTF-8 |
| 28-5 | Spreadsheet program | A tool for entering text and numbers in a grid, doing calculations, and sorting |
| 28-5 | Cell | A single square in a spreadsheet |
| 28-5 | Formula | Instructions for a calculation written in a cell |
| 28-5 | CSV injection | A value from outside goes into a CSV and acts as a formula in a spreadsheet against the wishes of the person opening it |
| 28-5 | trim_start | A method that borrows the part of a string left after skipping leading spaces, line breaks, and other whitespace |
| 28-5 | starts_with | A method that checks whether a string starts with what you specify |
| 28-5 | Character literal | A single character value in straight single quotes |
| 28-5 | `\t` | How to write one tab character in Rust |
| 28-6 | Content-Disposition | A header telling the browser how to handle the returned contents |
| 28-6 | attachment | A setting that asks the browser to offer the contents as a file you can save |

### At the end of Volume 2

Volume 2 implemented the three stages introduced in 14-1:

- **Chapters 14–17 (Input & notifications)**: Server-side form validation, cross-site submission blocking, and local email notification verification.
- **Chapters 18–23 (Persistence & updates)**: Storing and reading data in D1, KV, and R2, cache invalidation, and scheduled jobs.
- **Chapters 24–28 (Auth, authorization & private exports)**: Sessions, six-digit one-time-code login, role authorization, per-member Server Islands, and private CSV downloads.

Across all three stages, the recurring design question is which rows and columns may be exposed to the current visitor. Hermet enforces entrance authentication and authorization, while filtering rows with `WHERE member_id = ?1` remains application code’s responsibility. We fulfilled the 14-1 goal of verifying private-record isolation across two members both on screen (Chapter 27) and in downloaded files (Chapter 28).

#### Before you decide to go live

Every check in this volume ran with `--mode local` and two fictional accounts. Before deciding to deploy a site handling real customers’ emails and records, review the prerequisites noted in Chapter 1:

- **Hermet maturity**: The top of the README says that Hermet is under active development and that its API will change. It also asks you to review its safeguards and limits against your site’s requirements before deploying to production. `SECURITY.md` states that Hermet has not undergone an independent security audit.
- **Boundary of responsibility**: Application-level row filtering such as `WHERE member_id = ?1` is outside Hermet’s checks and tests, and `SECURITY.md` explicitly excludes site-specific application code. Local substitutes used by `hermet dev` are also less strict than production Cloudflare services.

We revisit pre-launch security reviews and ongoing operations in Chapter 38 (Security basics) and Chapter 40 (Deploying to production and ongoing operations).

### On to the next chapter

Every request in Volume 2 completed synchronously before returning HTML or a file. Volume 3 introduces queues for time-consuming work—separating “request accepted” from “work completed.” Because Volume 3 starts with a new project, this concludes our work in `bookshop/login`.

Next up — Chapter 29 — Putting time-consuming work on a queue
