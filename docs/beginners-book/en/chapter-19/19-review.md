## Chapter 19 review — How many sticky notes are left?

Just before closing, Aki calls over, “How many tasks do we have left today?” There are three on the screen by the register and four rows in the ledger. What should we tell Aki?

In this chapter we saw a sticky note disappear from in front of us several times. When we finished a task. When we cleared it away. When the screen changed and the button we had a moment ago no longer worked. Finally let’s use the numbers to follow what disappeared and what stayed.

### Lay them out in the order we followed

Going through each step just once in the order we described, we had five numbers come up along the way in the tasks table.

| Number | Words on the note | At closing |
|---|---|---|
| 1 | Restock bookmarks | Cleared away after finishing |
| 2 | Put up the poster | Still to do |
| 3 | O'Brien — put the book back on the shelf | Still to do |
| 4 | Tidy the shelf | Marked done and kept |
| 5 | Tidy the shelf | Still to do |

If the question is “Which ones do we have a record of in the table?” it’s the four rows from number 2 through number 5. For “How many tasks do we have left today?” it’s numbers 2, 3, and 5, so three in all. What if someone asks, “How many completed tasks?” Here alone we might want to ask what they mean.

What we actually finished today was two tasks, restocking the bookmarks and tidying a shelf. But if we count rows with a mark for done right now we have just one, number 4. The task we deleted isn’t in the table anymore. We could make the table above because we kept a note about the bookmarks too here in the book.

### What changes on whose screen?

Let’s add a row for this chapter to the one-row table we made in the Chapter 12 review.

| Counter | Whose screen? | What changes? | Where’s the count? |
|---|---|---|---|
| Chapter 12 — Counting button | Only the tab where the person clicked | The displayed book count for the box whose button they clicked | Just a variable in that tab. It never reaches the server, the next tab, or even the same tab after reloading |
| Chapter 19 — Done button | The person who clicked sees it on returning to the list. Other tabs and other people see it when they reopen the page | The list of unfinished tasks and the count of completed tasks | The `tasks` table in D1. You get the same count whichever tab you reopen it in, even after restarting the server |

The number in Chapter 12 went away when we closed the tab. In this chapter we keep a record in the store’s ledger. In return we’ve seen screens left open with no idea that the ledger has changed, like tab B in 19-8. We’ll add rows to this table again in Chapter 30, when many people click at the same time, and Chapter 31, when we get news of a click to other people’s screens too.

### Who are we keeping a record for?

If the person on the morning shift just wants to know what to do next, our current list helps. But what if at the end of the month Aki says, “I’d like to see which tasks came up most often to help decide next month’s shifts”? We’d be stuck. Nowhere in the table have we written the date someone asked for a task or the date someone finished it. Every time we clear away finished rows we also have fewer records left to use for those counts.

The next time you make a table, before you decide on column names try skipping ahead in time to the end of the month. What people at the store will want to know that day changes what we ought to keep today. Even if we finish two tasks every night, if we delete them each time we might have zero marks for done left at the end of the month. Making a little screen and trying it out makes it easier to ask Aki too, “What would it be handy to know later?”

### Check your understanding

1. What trouble will we have if we choose the task to mark done using just the words “Tidy the shelf” without assigning numbers?
2. After you clicked “Add,” you got the original list back. Why didn’t reloading here add the same task again?
3. Why didn’t we have to ask the staff to take the `'` out of the middle of an English name?
4. We asked to mark number 4 done from an old screen and got a 404 back. Can we say from this alone that the row for number 4 was deleted?
5. We can see three tasks on the list. Why are those three still there even after we click “Delete all completed tasks”? Assume no one else on staff changes anything.
6. If we can read a table with `Shared`, does that mean it’s fine to take any column and show it to anyone?
7. The book count button in Chapter 12 went back to zero books when we opened a new tab. The “Completed tasks: 1” in this chapter stays at 1 even in a new tab. Where does that difference come from?
8. We clicked “Add” with a column name mistyped in the SQL and got a 500. Will having the staff member rewrite the name of the task fix it?

### Answers and explanations

1. We had two requests in the same words. If we want to mark just one, we need numbers to tell the two notes apart.
2. The handler that accepted the addition directed us to `/tasks` with a 303 and we read the list with the `GET` that followed. What the reload repeated was `GET /tasks`. We didn’t repeat `POST /tasks/add` for adding the task.
3. We wrote `?1` inside the SQL and passed the name separately with `bind`. The name becomes one value, mark in the middle and all.
4. No. There was no row meeting both conditions, number 4 and still unfinished. We’d get the same answer even if number 4 was still there with a mark for done.
5. The list chooses rows with 0 for `done`. The deletion chooses rows with 1. None of the three tasks we could read on screen qualifies for clearing away yet.
6. Even restricting the way we can read doesn’t decide what the words inside mean. It’s the job of the person choosing which columns and rows to read to pick only information it’s fine for the readers of the page to see.
7. The number in Chapter 12 was only in a variable in that tab. In this chapter `load` makes the number by counting rows in `tasks` in D1 every time we open the page. Whichever tab we open it in, we count the same table so we get the same number. But a screen already open keeps the old number until we reopen it.
8. No. D1 couldn’t find the column and returned an error that became `Reject::Internal` through `?`. The reason’s in the log in the server window. The developer who reads that log is the one who fixes it.

### Key terms

#### Make a record of a task

| First seen | Term | What to remember |
|---|---|---|
| 19-1 | To-do list | List of things still to do |
| 19-1 | `UPDATE` | SQL for changing the contents of existing rows |
| 19-1 | `DELETE` | SQL for removing rows from a table |
| 19-1 | CRUD | Name for the four operations create, read, update, and delete |
| 19-1 | `AUTOINCREMENT` | Keeps automatic numbering from reusing previously used and committed numbers |
| 19-1 | `DEFAULT` | Sets the value for a field left out when adding a row |
| 19-1 | `CHECK` | Gives a table a condition the values we record have to meet |
| 19-1 | `IN` | SQL for checking whether the value on the left matches any of a list of values |

#### Exchange values with D1

| First seen | Term | What to remember |
|---|---|---|
| 19-2 | `d1` | Method that gets access to D1 under the specified name |
| 19-2 | `worker::D1Database` | Rust type for having D1 run SQL on Workers |
| 19-2 | `?1` | Place in SQL where we’ll pass the first value later |
| 19-2 | Placeholder | Mark reserving a space in a statement for a value to go later, like `?1` in SQL |
| 19-2 | `prepare` | Method that takes SQL and gets it ready to run |
| 19-2 | `bind` | Method that connects values to prepared SQL |
| 19-2 | `into` | Method that converts a value to the type the receiving side needs |
| 19-2 | `run` | Method for asking to run prepared SQL |

#### Check which rows we could change

| First seen | Term | What to remember |
|---|---|---|
| 19-4 | `SET` | Specifies the field and value for an update |
| 19-4 | `AND` | Means the conditions on both sides hold |
| 19-4 | `RETURNING` | Asks for specified values back from rows we actually changed |
| 19-4 | `ok_or` | Method that turns an `Option` into a `Result`, success if there’s a value inside and the specified error if there isn’t |
| 19-4 | `first` | Method for getting a value from the first row of a query result |
| 19-4 | `is_none` | Method for checking whether an `Option` is `None` |
| 19-4 | `COUNT(*)` | Counts the rows meeting a condition |
| 19-4 | `AS` | Gives a name to something like a result we’re taking out |

#### Separate input and instructions

| First seen | Term | What to remember |
|---|---|---|
| 19-6 | Parameterization | Way to separate SQL instructions from values passed in later |
| 19-6 | SQL injection | Attack that causes unintended operations by getting input text interpreted as part of SQL instructions |

#### Report a failure

| First seen | Term | What to remember |
|---|---|---|
| 19-8 | `Reject::Internal` | Rejection that logs the reason and gives the browser only 500 and `Internal Server Error`. Errors returned with `?` become this |

### On to the next chapter

At this store, if we went back to get the list again after writing, we could see the task we’d just asked for. There was a small assumption behind this. We’d chosen `Cache::None`, a setting that took us to read the table as it was each time we opened `/tasks`.

But for an announcement a lot of customers will read, we’d like to keep the page we made for a little while. Remember how in Chapter 7 we learned that even a “not found” response could have a copy kept for 60 seconds? Back then the only way to add books was to deploy the store again, and since that gave us a fresh start with no copies it didn’t cause any trouble. Things are different now. Both books and tasks are in D1, and the contents can change without us rewriting code.

Aki changes the starting time for the reading group in the announcement on the bulletin board from 2 p.m. to 3 p.m. It’s definitely been saved, yet a customer looking at the board calls to say, “It still says 2 p.m.” The step that’s served us so well until now, “First, reopen the page,” won’t solve it on its own this time. When will what we’ve kept in D1 and what we can read on screen be the same?

Next up — Chapter 20 — Showing changes on the page
