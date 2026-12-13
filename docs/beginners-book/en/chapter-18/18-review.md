## Chapter 18 review — Look for a book missing from the shelf

“Have you put *Reading Picture Books Aloud* on the list yet? All I can see here is *Rust for Beginners*.”

Suppose Aki tells you that. We certainly wrote the file for the third book. Should we try adding the same book again?

Wait a moment. What’s interesting is that the second book is out of sight too. Partway through this chapter we also saw a shelf with just one book on it. Where was the second book then?

### Look for the same book in two places

The first place is inside the database. Run the local server in `bookshop/catalog` and from another window you can ask directly for all the books in number order.

```sh
hermet dev d1 DB "SELECT id, title, author, price_yen FROM books ORDER BY id"
```

The second is `/books` open in a browser. Here we have the books the page’s `load` chose. If we can read three books in the first place and get just one here, we know the database already has records for three books.

That’s when we’d want to see the `let sql` line in `src/pages/books.rs`. If we still have the `WHERE id = 1` from when we asked for just book number 1, we’ll get one book however often we reopen the page. Now we can check two things separately, what’s in the table and what we’re taking out of it to display.

One more thing, try comparing the price of the same book in the two windows. The `price_yen` in the terminal and the “¥2800” on the page come from the same row in the same table. We won’t run into what we worried about in 18-1, the day the sheet beside the phone and the list in the store disagreed about a price. If there’s a difference here, it’ll be in which rows we chose rather than in the price.

If instead the page gives us 500 and nothing shows up, suspect a problem reading the table before the way we chose rows. First see whether there’s a line starting with `load /books:` in the server window.

If you tried this locally, stop the server with `Ctrl + C`.

### Check your understanding

1. Two books with the same title by different authors have arrived. Which field of `books` can we use to pick one book without getting them mixed up?
2. When we looked for number 99, `success` was `true` and `results` was `[]`. What did we learn?
3. We can see three books in number order. If we take out `ORDER BY id`, can we promise they’ll come out in the same order next time?
4. Once we write `.shared_d1(crate::bindings::DB)`, is it fine to show everyone the other tables in that same database too?
5. To add a fourth book, can we open the file for the third book we’ve already applied and add to the end of it? Do we need to change the page template too?
6. We’ve decided to take book number 1 off the list and deleted its row from the table. If we give a new book that comes in next month the available number 1 and add it, will the table accept it? Should we give it that number?

### Answers and explanations

1. Use `id`, which we made the primary key. Even with the same title, if we give the books different numbers we can tell which one we mean.
2. The SQL ran successfully. In the current table zero rows meet that condition. There could still be books elsewhere in the table.
3. We can’t promise that. If we’d like the numbers read smallest first, we’ll ask for that order at the end of the SQL.
4. No. What we registered is a database we can use to read shared data. The person making the page chooses which rows and columns it’s fine to take from which tables.
5. Keep the file we’ve already applied and write an instruction to add a row in a new file with a new number. Our list uses the same template for as many books as we get back, so we don’t need HTML just for the fourth book.
6. The table will accept it. The primary key refuses a number only when it duplicates one in a row there now. But as we decided in Chapter 7, we won’t reuse a number we’ve given out for another book. A customer with a bookmark would end up at a book they don’t recognize. Give the new book a number we’ve never used before.

### Key terms

| First seen | Term | What to remember |
|---|---|---|
| 18-2 | D1 | Cloudflare’s database service where we can write information into tables and choose the rows we need to read |
| 18-2 | SQLite | Software we can build into a program to handle reading and writing a database |
| 18-3 | Table | Keeps information in a database with matching fields lined up |
| 18-3 | Column | One field going down a table. Our four are number, title, author, and price |
| 18-3 | Row | A group of information going across a table. In this chapter one row for each kind of book |
| 18-3 | Primary key | Field or combination of fields chosen to tell rows apart in a table |
| 18-3 | `INTEGER` | Tells SQLite we’d like integers in this column |
| 18-3 | `TEXT` | Tells SQLite we’d like strings in this column |
| 18-3 | `NULL` | Special marker for the absence of a value |
| 18-3 | `NOT NULL` | Rules out a missing value |
| 18-4 | SQL | Language for making tables and getting the information we want out of them |
| 18-4 | `FROM` | Says which table to get information from |
| 18-4 | `WHERE` | Gives the condition for choosing rows |
| 18-4 | `SELECT` | Reads data by specifying what we want in the result |
| 18-4 | `ORDER BY` | Specifies the order of results |
| 18-5 | Initial data | Information we put in when we start using a database |
| 18-5 | Migration | Takes a database to its next state as we apply changes in order |
| 18-5 | `CREATE TABLE` | Instruction to make a new table |
| 18-5 | `PRIMARY KEY` | Makes a column the primary key |
| 18-5 | `INSERT INTO` | Instruction to add a new row to a specified table |
| 18-5 | `VALUES` | Signals the list of values we’ll put in with `INSERT INTO`, in the same order as the columns |
| 18-6 | `hermet dev d1` | Command for giving SQL instructions to the D1 database the running local server uses |
| 18-6 | `--fresh` | Option that erases what’s saved locally for the target mode and starts the local server from an empty state |
| 18-7 | `Shared` | Type Hermet gives us for reading data shared by everyone |
| 18-7 | `.shared_d1()` | Registers a D1 database we’re allowed to read through `Shared` |
| 18-8 | `u32` | Rust type for integers from 0 to 4,294,967,295. Negative numbers won’t fit |
| 18-8 | Deserialization | Reading data we receive back into values we use in a program |
| 18-8 | `Deserialize` | Trait that tells Serde what kind of value to read data back into |
| 18-8 | `shared.all` | Method for getting all the rows of a SQL result together when we make a shared page |

### On to the next chapter

What added the third book to our list was a new migration file. We got by without touching the program or the template, but the people who wrote that file were still us, the people making the page.

The bookstore has things to keep a note of besides new arrivals. One of them is a little job for tomorrow morning that someone asks you to do just before closing time. The person asked might jot it down on the back of their hand for now and go home. But the person who opens up first thing tomorrow morning might be someone else.

Having the staff ask us for a SQL file each time wouldn’t be quick enough. We’d like them to be able to write a line themselves from the bookstore’s page, mark it when it’s done, and erase it when it’s no longer needed. In the next chapter we’ll add a list of jobs around the store to this ledger where we put the books.

Next up — Chapter 19 — Adding, updating, and deleting data
