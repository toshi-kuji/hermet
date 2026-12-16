## Chapter 19 review — How many sticky notes are left?

Just before closing, Aki calls over, “How many tasks do we have left today?” The register screen shows three unfinished tasks, while the D1 table still holds four rows. Let’s review the outcome of this chapter’s CRUD operations using the task IDs and database state.

### State transitions of the five tasks handled in this chapter

Following each exercise step once introduces five IDs in the `tasks` table:

| ID | Title | State at closing |
|---|---|---|
| 1 | Restock bookmarks | Marked done (`done = 1`), then deleted |
| 2 | Put up the poster | Unfinished (`done = 0`) |
| 3 | O'Brien — put the book back on the shelf | Unfinished (`done = 0`) |
| 4 | Tidy the shelf | Marked done (`done = 1`), still in table |
| 5 | Tidy the shelf | Unfinished (`done = 0`) |

Four rows remain in the table (IDs `2`–`5`), and three tasks are still unfinished (IDs `2`, `3`, and `5`). Although two tasks were actually completed today (IDs `1` and `4`), ID `1` was physically removed with `DELETE`, so `WHERE done = 1` counts only one completed row (ID `4`).

### Comparison of client state (Chapter 12) and D1 persistence (Chapter 19)

Adding this chapter’s D1-backed state to the Chapter 12 review table highlights the architectural shift:

| Counter | Affected screens | What changes | Where state lives |
|---|---|---|---|
| Chapter 12 — Counting button | Only the tab where the button was clicked | Book count for the clicked box | Tab-local memory variable only (lost on reload, never shared with server or other tabs) |
| Chapter 19 — Done button | Clicker’s screen after redirect; other tabs/devices once reopened | Unfinished list and completed count | D1 `tasks` table (same values across tabs and server restarts) |

Persisting in D1 survives tab closes and restarts, while already-open tabs (like tab B in 19-8) stay stale until reloaded. Concurrent shared counters are covered in Chapter 30, and live updates to open tabs in Chapter 31.

### Designing tables backward from reporting and retention requirements

The current `tasks` table works for tracking what to do next, but cannot answer month-end questions such as “which tasks occurred most often” because it has no created/completed timestamps and physically deletes completed rows.

When designing a schema, consider future reporting and audit requirements before finalizing columns and deciding between physical deletion and archiving/soft deletion.

### Check your understanding

1. What problem occurs if we select a task to mark done solely by the text “Tidy the shelf” without using an `id`?
2. After clicking “Add” and returning to the list, why does reloading the browser not insert a duplicate task?
3. Why did staff not need to strip the apostrophe (`'`) from an English author’s name before submitting?
4. If clicking “Done” for ID `4` from a stale tab returns `404`, does that prove row `4` was deleted?
5. With three unfinished tasks visible on screen, why do all three remain after clicking “Delete all completed tasks” (assuming no concurrent changes by others)?
6. If a table is read through read-only `Shared`, is it automatically safe to display any column to any visitor?
7. Chapter 12’s counter resets to `0` in a new tab, whereas “Completed tasks: 1” remains `1` in a new tab. Where does this difference come from?
8. If clicking “Add” returns `500` due to a misspelled column name in SQL, will asking the user to re-enter the task name fix it?

### Answers and explanations

1. When multiple tasks share the same title, the server cannot uniquely identify which row to update. Each row needs an immutable `id`.
2. The `POST /tasks/add` handler returns a `303` redirect to `/tasks`, causing the browser to fetch the list with `GET /tasks`. Reloading only repeats `GET /tasks`, not `POST /tasks/add`.
3. Parameterization (`?1` with `bind`) passes the input as a single data value separate from SQL syntax, so `'` never breaks string delimiters.
4. No. It only means zero rows matched `WHERE id = ?1 AND done = 0`; an already-completed row (`done = 1`) returns the exact same `404`.
5. The list queries `WHERE done = 0`, whereas bulk deletion targets `WHERE done = 1`, so unfinished rows are unaffected.
6. No. Read-only access does not prevent exposing sensitive or personal data stored in columns; selecting safe columns and rows is the developer’s responsibility.
7. Chapter 12’s count lived only in a tab-local variable. Here, `load` executes `COUNT(*)` against D1’s `tasks` table on every page load, returning the same count in any new tab (already-open tabs update once reopened).
8. No. D1 rejected the invalid column name and `?` converted it into `Reject::Internal` (`500`). The developer must inspect server logs and fix the SQL.

### Key terms

#### Make a record of a task

| First seen | Term | Summary |
|---|---|---|
| 19-1 | To-do list | List for tracking pending tasks |
| 19-1 | `UPDATE` | SQL statement that modifies existing rows in a table |
| 19-1 | `DELETE` | SQL statement that removes rows from a table |
| 19-1 | CRUD | Collective term for Create, Read, Update, and Delete |
| 19-1 | `AUTOINCREMENT` | SQLite constraint preventing auto-assigned primary keys from reusing previously committed IDs |
| 19-1 | `DEFAULT` | Constraint setting the initial column value when omitted on `INSERT` |
| 19-1 | `CHECK` | Constraint validating that column values satisfy a condition |
| 19-1 | `IN` | SQL operator checking whether a value matches any item in a list |

#### Exchange values with D1

| First seen | Term | Summary |
|---|---|---|
| 19-2 | `d1` | Method on `deps.bindings()` to obtain a named D1 database handle |
| 19-2 | `worker::D1Database` | Rust type for executing SQL against D1 on Workers |
| 19-2 | `?1` | Numbered placeholder marking the first bound value in SQL |
| 19-2 | Placeholder | Marker reserving a slot in SQL for a separately bound value (e.g., `?1`) |
| 19-2 | `prepare` | Method that creates a prepared statement from a SQL string |
| 19-2 | `bind` | Method that binds values to placeholders in a prepared statement |
| 19-2 | `into` | Method that converts a value into the target type expected by the caller |
| 19-2 | `run` | Method that executes a prepared SQL statement |

#### Check which rows we could change

| First seen | Term | Summary |
|---|---|---|
| 19-4 | `SET` | Clause in `UPDATE` specifying columns and their new values |
| 19-4 | `AND` | Logical operator requiring both conditions to be true |
| 19-4 | `RETURNING` | SQL clause returning specified columns from affected rows |
| 19-4 | `ok_or` | Method converting `Option` into `Result` (`Ok` if present, specified `Err` if absent) |
| 19-4 | `first` | Method retrieving a column value from the first row of a query result |
| 19-4 | `is_none` | Method checking whether an `Option` is `None` |
| 19-4 | `COUNT(*)` | SQL aggregate function counting rows matching a condition |
| 19-4 | `AS` | Keyword assigning an alias to a result column |

#### Separate input and instructions

| First seen | Term | Summary |
|---|---|---|
| 19-6 | Parameterization | Technique separating SQL structure from external data using placeholders and `bind` |
| 19-6 | SQL injection | Attack that causes user input to be interpreted as SQL instructions |

#### Report a failure

| First seen | Term | Summary |
|---|---|---|
| 19-8 | `Reject::Internal` | Rejection type for `?`-propagated errors that logs details server-side and returns only `500 Internal Server Error` |

### On to the next chapter

In `/tasks`, setting `Cache::None` ensured that reloading the list after a write always reflected the latest D1 data.

However, high-traffic announcement pages benefit from caching. When D1 data changes under a cached page, visitors continue seeing stale content even after reloading until the cache expires or is invalidated. In the next chapter, we implement cache purging and tag-based purging so D1 updates appear promptly on cached pages.

Next up — Chapter 20 — Showing changes on the page
