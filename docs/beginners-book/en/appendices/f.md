## Appendix F — Getting started with SQL and SQLite

“Which books did Suzuki star? How many people chose each one?” The catalog has the book numbers and titles. A separate table tells us which books Suzuki starred. When we find the same book number in both tables, we can follow it all the way to the title.

Feel free to open this appendix at the question you want to answer. If you follow the SQL in order, you’ll start with a three-book catalog and two people’s stars and work your way up to looking through your own shelf.

### What do you want to do?

| Task | SQL to look for | Where we used it |
| --- | --- | --- |
| Decide what a table will look like | `CREATE TABLE`, `PRIMARY KEY` | 18-3, 18-5 |
| Specify what goes into a row | `INSERT INTO`, `VALUES` | 18-5, 19-2 |
| Choose the rows you want | `SELECT`, `FROM`, `WHERE` | 18-4 |
| Put rows in order | `ORDER BY`, `ASC`, `DESC` | 18-4, 35-4 |
| Take just a portion | `LIMIT`, `OFFSET` | 23-6, 35-4 |
| Edit or remove existing rows | `UPDATE`, `SET`, `DELETE` | 19-3 through 19-5 |
| Supply a value later | `?1`, `?2` | 19-6 |
| Keep two people’s records separate | `WHERE`, `AND`, a composite primary key | 27-2 through 27-4 |
| Search by word | `LIKE`, `OR` | 35-3 |
| Avoid adding the same number twice | `ON CONFLICT`, `DO NOTHING` | 23-4, 27-3, 29-4 |
| Commit several changes together | D1’s `batch` | 35-8 |
| Connect two tables | `JOIN`, `ON` | Figure F-2 in this appendix |
| Count stars even for books with none | `LEFT JOIN`, `GROUP BY`, `COUNT` | “Count the stars for each book” below |
| Find books nobody has starred | `LEFT JOIN`, `IS NULL` | “Select only the ones with no match” below |
| Investigate a search that reads a lot of rows | `CREATE INDEX` | The end of this appendix. See 40-7 for `rows_read`. |

SQL is a language for describing what you want to read from tables or what you want to change. SQLite is one piece of software that carries out those instructions. You can use SQLite’s SQL to work with tables in Cloudflare’s D1, too. Some features available in your local SQLite may be unavailable in D1 or through a particular Hermet function.

### The two tables we’ll use

We made the catalog table in the `catalog` site in Chapter 18 and the table of stars in the `signin` site in Chapter 27. Both sites do work for Hidamari Books, but they’re separate projects. To lay the tables side by side as we would on paper, we’ll put them together in a practice database. We’ll leave D1 in your existing projects alone.

The third book in the catalog is *Reading Picture Books Aloud*, the one we added for story time in Chapter 18. It’ll come in handy when we want to find the least expensive book or a book without a single star.

```text
books  Catalog                                        favorites  Stars

id  title                        author         price_yen   member_id   book_id
1   Rust for Beginners           Taro Yamada         2800   member-1          1
2   Introduction to Cloudflare   Hanako Suzuki       3200   member-2          1
3   Reading Picture Books Aloud  Akari Mori          1600   member-2          2
```

Figure F-1  Find the same book by number in the tables on the left and right

The `id` in the catalog on the left is a book number. So is `book_id` on the right. Book 1 has a single row in the catalog and shows up twice in the table of stars. Two people independently chose the same book.

Let’s say `member-1` is Tanaka and `member-2` is Suzuki. These IDs are for illustration. When we need to establish who someone is, we use the value verified through their session. We don’t know whether the Suzuki in this table has anything to do with Hanako Suzuki, the author in the catalog. A shared last name gives us no reason to link their records.

#### Set up the same two tables in SQLite for practice

You can run the SQL below in order in an empty SQLite database with no other tables. If you’d like to work through it on paper, start with Figure F-1.

To run it locally, use the `sqlite3` command that comes with SQLite. Many macOS installations already have it. On Linux you can install it as a package. On Windows, get it from the official SQLite website. Type just this one word in your terminal, with no filename.

```sh
sqlite3
```

Without a filename, `sqlite3` sets up an empty database in memory. Our local version (3.45.1) started with `Connected to a transient in-memory database.` and let us type SQL after `sqlite>`. Paste in the SQL from this appendix in order. You’ll see results such as `Reading Picture Books Aloud|1600`, with a `|` between columns. When you’re done, type `.quit`. All the tables you created and everything in them will disappear.

Leave `hermet dev d1` out of this exercise. That command sends SQL to D1 in the running bookstore. Creating practice tables or deleting rows there would change that store’s local records.

In SQLite, putting **`TEMP`** between `CREATE` and `TABLE` creates a temporary table that lasts until the current connection ends. If you close the connection halfway through, both the table and its contents are gone. Typing `.quit` in `sqlite3` closes that connection.

```sql
CREATE TEMP TABLE books (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    author TEXT NOT NULL,
    price_yen INTEGER NOT NULL
);

CREATE TEMP TABLE favorites (
    member_id TEXT NOT NULL,
    book_id INTEGER NOT NULL,
    PRIMARY KEY (member_id, book_id)
);

INSERT INTO books (id, title, author, price_yen) VALUES
    (1, 'Rust for Beginners', 'Taro Yamada', 2800),
    (2, 'Introduction to Cloudflare', 'Hanako Suzuki', 3200),
    (3, 'Reading Picture Books Aloud', 'Akari Mori', 1600);

INSERT INTO favorites (member_id, book_id) VALUES
    ('member-1', 1),
    ('member-2', 1),
    ('member-2', 2);
```

Each pair of parentheses after `VALUES` holds one row. Enclose strings in straight single quotes and write prices without thousands separators, as in `2800`. Put a comma between rows and a `;` at the end of the statement.

### Read one table

Suppose we want just the least expensive book in the store right now. We’d like its title and price. As you read the query, look for the table that will answer it and the part of the table we’ll use.

```sql
SELECT title, price_yen
FROM books
ORDER BY price_yen ASC, id ASC
LIMIT 1;
```

| Part of the query | What we decided |
| --- | --- |
| `FROM books` | Read the catalog. |
| `ORDER BY price_yen ASC` | Put the lowest prices first. |
| `, id ASC` | Break ties by putting the lower book number first. |
| `LIMIT 1` | Take only the first entry. |
| `SELECT title, price_yen` | Give us the title and price. |

You’ll get *Reading Picture Books Aloud* at ¥1,600. If you ask for just one row without an `ORDER BY`, there’s no promise you’ll get the cheapest book. Decide what “first” means before you ask.

Next, let’s find out who starred book 1.

```sql
SELECT member_id
FROM favorites
WHERE book_id = 1
ORDER BY member_id;
```

You’ll get two rows, `member-1` and `member-2`. Notice how the leftmost columns of our two tables differ. In `books`, the condition `id = 1` picks out one book. In `favorites`, the condition `book_id = 1` picks out the records of the people who chose that book.

### Connect two tables to read the titles

Follow Suzuki’s rows in the table on the right. The `book_id` values are 1 and 2. Carry those numbers over to the catalog and you’ll find *Rust for Beginners* and *Introduction to Cloudflare*. We can ask for all of that in one SQL statement.

```sql
SELECT books.id, books.title
FROM favorites
JOIN books ON books.id = favorites.book_id
WHERE favorites.member_id = 'member-2'
ORDER BY books.id;
```

A **`JOIN`** lets you read rows from multiple tables in combination. The **`ON`** that follows introduces the condition for pairing up rows. The expression `books.id` means the `id` in `books`. Look to the left of the dot to see which table a column belongs to.

```text
Row from the left    Match on         Row from the right

member-2   1         ── 1 = 1 ──→     1  Rust for Beginners
member-2   2         ── 2 = 2 ──→     2  Introduction to Cloudflare
```

Figure F-2  This query starts with the stars and asks the catalog for the titles

The condition after `ON` says the book numbers must match. The one after `WHERE` says Suzuki must have starred the book. The first condition alone would also pair up Tanaka’s star on book 1 with its title. On a members-only page, remember the condition that limits the results to the current member.

Here we’ve written `'member-2'` as a fixed value so we can check our answer on paper. In the bookstore we’d put `?1` here and supply the value later. Put quotes around it as in `'?1'` and you’ll get a string consisting of a question mark and a digit.

### Count the stars for each book

Someone at the store says, “I’d like to know about the books that still don’t have any stars, too.” This time we’ll put the catalog first. We’ll keep books in the result even when we can’t find a single row with a star for them.

```sql
SELECT books.id, books.title, COUNT(favorites.member_id) AS stars
FROM books
LEFT JOIN favorites ON favorites.book_id = books.id
GROUP BY books.id, books.title
ORDER BY books.id;
```

A **`LEFT JOIN`** keeps a row from the table on the left even when there’s no match for it. The missing values on the other side get `NULL`. With **`GROUP BY`**, we group together rows that have the same values in the specified columns. Here we get one group per book.

**`COUNT(column)`** counts the rows with a value other than `NULL` in that column. We’ve used `AS stars` to give the count the name `stars`.

| id | title | stars |
| --- | --- | --- |
| 1 | Rust for Beginners | 2 |
| 2 | Introduction to Cloudflare | 1 |
| 3 | Reading Picture Books Aloud | 0 |

Book 3 has a row, too. But there’s no ID in that row for a member who starred it. If we used `COUNT(*)` here, we’d count the row we kept and get 1 for book 3. We want to show 0 when there are no stars, so we count values in the member column on the other side.

#### See the rows just before you count them

If every book ends up with at least one star, set `COUNT` aside for a moment and write just enough to pair the rows up. Remove `GROUP BY` from the query above and show `favorites.member_id` as it stands before we count it.

```sql
SELECT books.id, favorites.member_id
FROM books
LEFT JOIN favorites ON favorites.book_id = books.id
ORDER BY books.id, favorites.member_id;
```

| `books.id` | `favorites.member_id` | Does `COUNT(*)` count it? | Does `COUNT(favorites.member_id)` count it? |
| --- | --- | --- | --- |
| 1 | `member-1` | Yes | Yes |
| 1 | `member-2` | Yes | Yes |
| 2 | `member-2` | Yes | Yes |
| 3 | `NULL` | Yes | No |

Two people picked book 1, so we have four rows at this point even though there are only three books in the catalog. When the same book number appears twice in a result, check the column on the right first. Removing the duplicate number here would turn two people’s stars into one.

If book 3 disappears altogether, check which table you put to the left of `LEFT JOIN` and any `WHERE` that comes later. You can keep the row with `NULL` on the right at first and still lose book 3 if you then limit the results to rows where the member ID equals `member-2`.

### Select only the ones with no match

We can also pick out book 3 on its own. **`IS NULL`** tests whether a column has no value.

```sql
SELECT books.id, books.title
FROM books
LEFT JOIN favorites ON favorites.book_id = books.id
WHERE favorites.member_id IS NULL
ORDER BY books.id;
```

When we created `favorites`, we wrote `member_id TEXT NOT NULL`. Any row with a matching star must have a value in the member column. That’s why we can use a `NULL` there as a sign that no row matched. Our only result is book 3, *Reading Picture Books Aloud*.

| What you’re looking for | How to tell |
| --- | --- |
| A `NULL` | Use `IS NULL`. An equality comparison with `= NULL` won’t do the job. |
| An empty string | `= ''` checks for a string of length zero. |
| No matches | With `SELECT title`, you get zero rows. |
| A count | With `SELECT COUNT(*)` and no `GROUP BY`, you get one row holding the number 0 even when there are no matches at all. |

### Read with the same conditions before making a change

Working only in our two practice tables, let’s remove Tanaka’s star once and then put it back. Compare the condition in the first query with the one in the deletion that follows.

```sql
SELECT member_id, book_id FROM favorites
WHERE member_id = 'member-1' AND book_id = 1;

DELETE FROM favorites
WHERE member_id = 'member-1' AND book_id = 1;

SELECT member_id FROM favorites
WHERE book_id = 1 ORDER BY member_id;

INSERT INTO favorites (member_id, book_id)
VALUES ('member-1', 1);
```

The `SELECT` in the middle shows just one row left for book 1, Suzuki’s `member-2`. Deleting by book number alone would have removed this one as well. After the last statement puts Tanaka’s star back, we have the same three entries as in Figure F-1.

To correct a price, we need the catalog. Again, we’ll use the practice tables to read the entry, check the result of changing it, and put the original value back.

```sql
SELECT id, price_yen FROM books WHERE id = 3;

UPDATE books SET price_yen = 1700
WHERE id = 3 RETURNING id, price_yen;

UPDATE books SET price_yen = 1600
WHERE id = 3 RETURNING id, price_yen;
```

Book 3’s price goes from 1600 to 1700 and back to 1600. An `UPDATE` or `DELETE` without a `WHERE` targets every row in the table. Before you run one, check the table name, the condition, and how many rows you really want to change.

Reading with `SELECT` first can’t prevent someone else from writing afterward. Specify the necessary conditions on the change itself and read the outcome with something like `RETURNING`. If several statements need to take effect together, that’s where the batch of changes from Section 35-8 comes in.

### What if we receive the same star again?

Tanaka’s star on book 1 is already back in the table. If someone stars the same book twice in quick succession from two screens, we’d like to keep the row we got first. Here we’ll specify what to do about a duplicate using the primary key of `favorites`.

```sql
INSERT INTO favorites (member_id, book_id)
VALUES ('member-1', 1)
ON CONFLICT(member_id, book_id) DO NOTHING;

SELECT member_id, book_id FROM favorites
WHERE book_id = 1 ORDER BY member_id;
```

The result has one row for `member-1` and one for `member-2`, both with 1 in `book_id`. We’ve decided that starring a book means “keep one copy of this pair.” If we were taking orders for one copy of a book at a time, the same person choosing the same book twice might represent two separate orders. The columns to use depend on what counts as the same entry.

| What counts as the same entry | What we check for a duplicate | What happens if it arrives again |
| --- | --- | --- |
| A star in this appendix | The member and book together | One star remains. Other members can star the same book. |
| An expected arrival in 23-4 | The report number | The original quantity and time of recording remain. A correction needs a new number. |
| A print request in Chapter 29 | The request number | Receiving the same request again won’t add another record of completion. |

You need a rule against inserting the same combination twice for the columns after `ON CONFLICT`. In our practice table, the `PRIMARY KEY (member_id, book_id)` at the beginning does that job. The `ON` we used earlier with `JOIN` tells us which rows to pair up. Here `ON CONFLICT` deals with duplicates.

### A one-row result can take many rows to find

Go back to the query that displays just the least expensive book. With `LIMIT 1`, we’ll get at most one row back. But how many rows will SQLite have to examine to choose that first book? Without a way to look through prices in order, there could be a cheaper book in the very last row.

**`CREATE INDEX`** is the SQL statement that creates an index to help find rows by the values in specified columns. Here we’ll make it possible to work through the entries in order by price, then book number. Run this just once on the practice table.

```sql
CREATE INDEX books_by_price ON books (price_yen, id);

SELECT title, price_yen
FROM books
ORDER BY price_yen ASC, id ASC
LIMIT 1;
```

We named the index `books_by_price`. The `ON books` names the table, and the columns in parentheses go from left to right in order of priority. We get the same result we did before creating the index, *Reading Picture Books Aloud* at ¥1,600. Even with an index, if we leave out `ORDER BY` there’s no guarantee we’ll get results in that order.

| A common lookup | What to check before considering an index |
| --- | --- |
| Find one book by number | `id` is already the primary key. What would you want to add for that same column? |
| Read the first few books in price order | Does `ORDER BY` start with price? Have you settled on an order for ties? |
| Find the books each member starred | The primary key of `favorites` starts with the member ID. |
| Find the members who starred each book | For `WHERE book_id = 1`, you want to start with the book number. The primary key above starts elsewhere. |

SQLite decides whether to use the index. Getting one row back from a catalog of three books tells us little about whether SQLite read fewer rows or took less time. In D1, start by comparing `rows_read` from Section 40-7 for the same query on the same data.

An index takes up storage, and adding a book or changing a price means updating the index as well. Start with the `WHERE` and `ORDER BY` clauses you use often. Look at both reads and writes to decide whether the index is worth adding. What we’ve checked here is the result in local SQLite.
