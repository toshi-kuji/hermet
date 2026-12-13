## Chapter 28 review — A book to keep after leaving the store

At the station bookstore, Tanaka opens the table from home. These two lines are still there.

```text
book_id,title
1,"はじめてのRust"
```

“Do you have this book?” To ask a staff member that, Tanaka doesn’t have to remember a Hidamari Books member number. The six digits from sign-in are nowhere on the sheet, either. What’s left is one short line that says which book Tanaka came to find.

### Work back from the sheet we took home

We added the marks on either side of the title `はじめてのRust` (*Rust for Beginners*) in `csv::row`. That way even a title with a comma reads as one title. If the text itself contains double quotes, we write each one twice.

Just before writing the text, we decided when to leave a title out of the take-home table. Whether wrapping text in quotes means it will always be treated as the characters you see depends on the tool the recipient uses to read it. Our tests went as far as checking which text came out for the beginnings we chose to handle.

The `1` to the left of the title came from `book_id` in `favorites`. We could show that number both in the shelf list and in the table, but this time we put it only in the table. We used the same condition to select it as when we showed the list of stars.

We used `session.user.id` to pick that row. At the entrance to `/shelf.csv` we checked again who was asking for the file. The person signed in might have changed between seeing the link and clicking it. And even before that we checked whether the request started from the bookstore page or the address bar. We don’t make a file for requests that start on another site’s page, even if the visitor is signed in.

### What changes after you receive a file?

Add a star to the shelf and the next table you take home will have one more row. The sheet Tanaka took home earlier stays as it was before the new star. Signing out can keep the next visitor from getting Tanaka’s table, but it can’t automatically put away a sheet someone’s already received.

So as we decide whose records to read, we also consider how many of the fields to include on the sheet we hand over. We compared the two tables from the first line to the very end to check that everything we needed was in there and everything else stayed out.

### Check your understanding

1. The title is `赤,青と"白"`. When you enclose it in quotes in CSV, why are there three double quotes after `白`?
2. Both Tanaka and Suzuki got through `.only_for([MEMBER])` at the file endpoint. How could we give them different tables?
3. One person received a CSV listing no books. Another received status code 401. How did the bookstore’s checks differ for those two people?
4. Why did we check the leading symbol even after putting quotes around the whole title field?
5. When we checked the two readers’ files, we emptied just one shelf. What would we miss if we only compared the two book counts at the start?
6. Tanaka could still read the sheet from the bookstore after signing out. Did `no-store` fail?
7. Tanaka posts the URL for `/shelf.csv` on a chat page open in a browser. What comes back when Suzuki, who’s signed in, clicks it? Compare that with Suzuki typing the same URL into the address bar.

### Answers and explanations

#### 1 Where the three marks come from

We write a single double quote in a title as two consecutive quotes in CSV. Then we add one more mark for the end of the title. The result is `"赤,青と""白"""`.

#### 2 Same entrance, different shelves

After deciding who could get through, we passed the member number verified through the session to `WHERE member_id = ?1`. We wrote the bookstore’s rule for selecting rows in the function that makes the file contents. Who can get through the entrance and which rows they can receive are two separate decisions.

#### 3 Zero books and 401

For the first person we checked the member label, then looked at the shelf and found no stars. For the second we couldn’t verify sign-in, so we stopped before looking at the shelf. We have no idea whether that shelf has any books.

#### 4 After the quotes come off

When a program extracts a field it removes the outer quotes. A spreadsheet program might read the remaining text as a formula. At this store we omitted a title from the take-home table only if it started in one of the ways we chose to check.

#### 5 Why change just one side?

If each person has one book, the counts still match even with the two sides completely switched. Check the numbers and titles, then empty just one shelf and save again. That way you can also check for an unwanted change in the other person’s table.

#### 6 A sheet you can read after signing out

Keeping a response to reuse for the next request is a separate matter from being able to read a file you took home. After signing out, we got a 401 when we sent a request to the same path. The `no-store` setting is doing its job. It’s up to the recipient to put away the sheet they took home.

#### 7 Where the link was posted

The request from the chat page on another site has `Sec-Fetch-Site: cross-site`, so Suzuki gets a 403 even while signed in. The function that makes the file never runs. Type the URL into the address bar and the request arrives with `none`. Suzuki gets a table for Suzuki’s own shelf, with one row for book 2. Neither way gives Suzuki the shelf of Tanaka, who shared the URL.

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
| 28-3 | Download::private | A setting that connects a file endpoint with the handler that prepares a file after checking the signed-in visitor’s session |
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

At the start of this volume, Hinata looked down at the bottom of the page and wrote one line. “What time does the reading group start?” The words that flowed from the store to its customers in Volume 1 changed direction in this volume, reaching the store from its customers. Let’s retrace the three stages we promised in 14-1.

In Chapters 14 through 17 we took in what customers had to say. The bookstore program checked the text from the form before trusting it. For entries we couldn’t accept, we gave a reason and asked for a correction. For entries we accepted, we let the customer know with a thank-you page. Gate turned down submissions that started on another site’s page before they reached the bookstore’s function. Finally we built a way to turn Hinata’s question into an email notification for Aki. Locally we kept a file with the message that would have gone out and checked it without actually sending it.

In Chapters 18 through 23 we kept what we received and the store’s own information. We wrote rows in D1 tables, read them back for display, and refreshed the page contents when they changed. We put small values in KV and files like cover pictures in R2. We also wrote a job that runs at a set time. Once we have a record of something, we can use it on the next visitor’s page, too. That’s why we started thinking about who should see things from the moment we wrote them down.

In Chapters 24 through 28 we tackled signing in. A session let us pick up where the same person left off. The six digits sent by email let us check that the visitor could receive mail at that address. We made a members-only page and gave two people opening the same shelf page their own stars. And in this chapter we put just that person’s rows on a sheet they could take out of the bookstore.

One question came up again and again through all three stages. Of the rows and columns in the table spread out on the desk, which can we give the person in front of us right now? An announcement might be a line anyone could read. A star on a shelf was a row we could give only to its owner. We could pick the right rows because we got the member number of the person we’d verified with six digits from the session. And we were the ones who passed that number to `WHERE`. Hermet enforces the rule about who can pass through the entrance. Once they’re through, choosing the right rows is the website’s responsibility.

In 14-1 we promised that at the end of this volume we’d check whether two members could use the same store without their private records getting mixed up. We answered that question by comparing Tanaka’s and Suzuki’s shelves from the first line to the end, both on the page and in the files.

#### Before you decide to go live

Everything we checked in this volume was at a local bookstore running with `--mode local`, using two fictional people. There are some things to know before you decide whether to put a website that holds actual customers’ email addresses and records online. In Chapter 1 we said we’d come back to this in Chapter 28.

At the top of the README, the developers describe the version of Hermet we use in this book as an early prototype. How you use it will continue to change. And Hermet hasn’t had an independent security audit. The README describes what Hermet protects, and Hermet’s own tests check those protections. That’s the extent of the verification. The README asks you to review it yourself before using it for a production website.

There’s another point to keep in mind. Hermet takes responsibility for the protections it promises. Choosing which rows of a table to give to whom, as in `WHERE member_id = ?1` in this chapter, is the bookstore program’s job. Neither Hermet’s checks nor its tests verify those choices. SECURITY.md, which explains where to report vulnerabilities, also says a website’s own code is out of scope. The same goes for cases where the local substitutes used by `hermet dev` are less strict than the real Cloudflare services.

So what you’ve learned to do in this volume is to check locally, using two fictional people, that their records stay separate. Keep that in mind when deciding whether to go live with a website that holds members’ information. We’ll return to what to review before going live in Chapter 38, on security basics, and Chapter 40, on deploying to production and running the site over time.

### On to the next chapter

In this volume the bookstore answered requests on the spot. A form came in and we sent a thank-you page. Someone followed the link on the shelf and we sent a file. Each time, by the time we sent a response we’d finished the work the person asked for.

What if the job can’t be done right away? Suppose Aki wants to put a reading group notice in the window and asks the little printer by the register to print it. Does Aki have to wait in front of the screen until the paper comes out? What work is left between the moment we can say “We’ve got your request” and the moment we can say “It’s ready”?

Volume 3 starts by separating those two replies. We’ll begin the new volume with a new project, so this is where we wrap up `signin`.

Next up — Chapter 29 — Putting time-consuming work on a queue
