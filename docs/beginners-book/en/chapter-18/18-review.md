## Chapter 18 review — Look for a book missing from the shelf

“Have you put *Reading Picture Books Aloud* on the list yet? All I can see here is *Rust for Beginners*.”

Suppose Aki reports this. The migration file for the third book is already written, and the second book is missing as well. Before inserting the book again, isolate whether the cause lies in the database contents or in the page query.

### Isolating database state from page query behavior

When expected rows do not appear, check the database layer and the rendered page layer separately.

1. **Inspect the database directly**: Start the local server in `bookshop/catalog` and query all rows from `books` in a second terminal:

```sh
hermet dev d1 DB "SELECT id, title, author, price_yen FROM books ORDER BY id"
```

2. **Inspect the rendered page**: Open `/books` in a browser and compare what `load` renders against the CLI output.

Use these diagnostic rules:

- **D1 returns 3 rows while `/books` shows 1 row**: All three records exist in the database. Check `let sql` in `src/pages/books.rs` to verify `WHERE id = 1` was not left behind.
- **Consistency of displayed values**: Both `price_yen` in the terminal and “¥2800” on `/books` come from the same row in the same table. Any discrepancy reflects which rows were selected rather than mismatched price data.
- **HTTP 500 with no list rendered**: Suspect a table-read or deserialization error before checking filter conditions. Look for a line starting with `load /books:` in the server terminal.

When finished testing locally, stop the server with `Ctrl + C`.

### Check your understanding

1. Two books with the same title by different authors arrive. Which column of `books` lets you identify a specific book unambiguously?
2. Querying book 99 returned `success: true` and `results: []`. What does this tell you?
3. Three books currently appear in ID order. If you remove `ORDER BY id`, can you guarantee they will return in the same order next time?
4. Does declaring `.shared_d1(crate::bindings::DB)` mean every other table in that same database is safe to expose publicly?
5. To add a fourth book, can you append to the already-applied third migration file? Do you also need to edit the page HTML template?
6. After deleting book 1 from the table, if a new book arrives next month and you assign it `id = 1`, will the table accept it? Should you reuse that number?

### Answers and explanations

1. Use `id`, the primary key column. Even when titles match, unique IDs identify each row unambiguously.
2. The SQL executed without error, and zero rows in the current table matched the condition. Other rows may still exist in the table.
3. No. Always include `ORDER BY id` at the end of the query when ascending ID order is required.
4. No. `.shared_d1()` registers the database for shared reads; deciding which tables, columns, and rows are safe to expose remains the responsibility of the developer writing the page’s SQL.
5. Do not modify an applied migration file; create a new numbered migration file containing the `INSERT INTO` statement. Because the list repeats the same `row.html` template for every returned row, no HTML template changes are required.
6. The table will accept it, because a primary key rejects only duplicates of currently existing rows. However, following Chapter 7’s rule, never reuse a retired ID for a different book—visitors with bookmarks would land on the wrong book. Assign a fresh, unused ID instead.

### Key terms

| First seen | Term | What to remember |
|---|---|---|
| 18-2 | D1 | Cloudflare’s database service for storing data in tables and querying selected rows |
| 18-2 | SQLite | Embeddable database engine that handles reading and writing tables |
| 18-3 | Table | Structured storage in a database organizing records with matching columns |
| 18-3 | Column | A single vertical field in a table (here: ID, title, author, price) |
| 18-3 | Row | A horizontal record of related values (here: one row per book) |
| 18-3 | Primary key | Column or combination of columns uniquely identifying each row in a table |
| 18-3 | `INTEGER` | SQLite column type declaration for integers |
| 18-3 | `TEXT` | SQLite column type declaration for strings |
| 18-3 | `NULL` | Special value representing the absence of a value |
| 18-3 | `NOT NULL` | Constraint forbidding `NULL` values in a column |
| 18-4 | SQL | Query language for creating tables and reading or manipulating data |
| 18-4 | `FROM` | Clause specifying the target table to read from |
| 18-4 | `WHERE` | Clause specifying row-filtering conditions |
| 18-4 | `SELECT` | Statement specifying which columns to read from a table |
| 18-4 | `ORDER BY` | Clause specifying the sort order of query results |
| 18-5 | Initial data | Seed records inserted when setting up a database |
| 18-5 | Migration | Ordered set of changes applied sequentially to advance database state |
| 18-5 | `CREATE TABLE` | SQL statement to create a new table |
| 18-5 | `PRIMARY KEY` | Constraint designating a column as the primary key |
| 18-5 | `INSERT INTO` | SQL statement to insert a new row into a table |
| 18-5 | `VALUES` | Clause listing column values in the same order as `INSERT INTO` |
| 18-6 | `hermet dev d1` | Command for running SQL against the local dev server’s D1 database |
| 18-6 | `--fresh` | Option that clears local state for the target mode and starts the dev server clean |
| 18-7 | `context::Page` | Type of the context received by the `load` of a shared page that reads a database or KV |
| 18-7 | `Shared` | Read-only type for data shared by all visitors. `ctx.shared()` returns a reference to it (`&Shared`) |
| 18-7 | `.shared_d1()` | Manifest method registering a D1 binding as readable through `Shared` |
| 18-8 | `u32` | Rust integer type covering 0 through 4,294,967,295 (non-negative only) |
| 18-8 | Deserialization | Converting incoming external data into typed values inside a program |
| 18-8 | `Deserialize` | Serde trait defining how incoming data maps into a Rust type |
| 18-8 | `ctx.shared().all` | Method executing a SQL query and returning all matching rows for a shared page |

### On to the next chapter

In this chapter, you implemented read-only D1 queries (`SELECT`) and added records via migration files. However, adding data still requires a developer to write SQL migrations rather than letting users modify data from the web UI.

In the next chapter, you will implement create, update, and delete operations against D1 so bookstore staff can add, mark complete, and remove store tasks directly from web pages.

Next up — Chapter 19 — Adding, updating, and deleting data
