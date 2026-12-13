## Chapter 23 review — Handing over a morning job

There’s a little slip up by the register at Hidamari Books again today. Report 33, 8 books. Underneath, it says to pick them up at the register. Anyone reading that slip on the website now sees nothing of the order the reports came in or the things that went wrong along the way.

### What Aki has on hand

Let’s read the files we left in `bookshop/dashboard` in the order of the morning’s work. The `delivery.json` we put on our computer in our role as new releases coordinator is a sample of our first report, Report 31. Once the job starts, the program goes to KV to pick up the message.

| File | What we decided at the bookstore |
|---|---|
| `cloudflare.rs` | The schedule in UTC for nine every morning and the places to pass messages and keep records |
| `src/lib.rs` | Where to receive the scheduled signal and pass it to Hermet |
| `src/manifest.rs` | Which morning job to call, where pages can read, the page paths, and how to handle copies |
| `src/job.rs` | How to read a message, when to write it down, and how to log the reason we couldn’t read it |
| `db/migrations/DB/0001_arrivals.sql` | The three values to keep in each row and the number we can’t use twice |
| `src/pages/arrivals.rs` | Which row and which instructions to read when a customer arrives, and how to show the time |
| `src/pages/arrivals.html` | Which order to show the two pieces of text in |

Locally, we took on sending the signal ourselves. We haven’t verified getting called at nine in the morning in the cloud. Remember, just after we change a schedule we might even miss a run. Still, we could see what we’d have before a report came, after one arrived, and after we got a faulty one, all without waiting days to find out.

### What we’ve put away in Part 5

Since Chapter 18, Hidamari Books has been putting all sorts of things away in Cloudflare. Let’s take inventory.

| Where | What we stored | Chapter |
|---|---|---|
| D1 | Book details | Chapter 18 |
| D1 | The bookstore’s task list | Chapter 19 |
| D1 | Notices on the bulletin board | Chapter 20 |
| KV | This week’s news banner | Chapter 21 |
| R2 and D1 | Cover images and which book uses which image | Chapter 22 |
| D1 and KV | Arrival records and pickup instructions | Chapter 23 |

We also learned two ways of keeping things up to date. A purge, from Chapter 20, gets old copies removed after a change. The scheduled job in this chapter checks what’s come in from outside and writes it down at a set time.

Read the middle column of the table from the top again. Book details, notices, covers, expected arrivals. Tanaka and Suzuki get the same answer whichever of them looks. Everything we stored in Part 5 was the same for everyone who came in. That’s just what made it possible to hand the next person a copy of a page we’d made once.

### Check your understanding

1. The new releases coordinator has Report 34, newer than Report 33. The bookstore went to check one minute before Report 34 was put out. No matter how often a customer opens the page, they get Report 33. Where can you look to see why?
2. `{"issue":34,"copies":"0"}` and `{"issue":34,"copies":0}`. You can read both as “zero books,” but which one can the bookstore put on record?
3. `hermet dev cron` said `Done`. Why isn’t this enough on its own to prove we recorded a new message? Think about what might happen even with everything working.
4. After we got Report 34, Report 29 turned up. We’d never read it before. The time we read Report 29 is later, yet the page shows Report 34. Which line decided that?
5. Starting next week the new releases coordinator wants to correct book counts under the same report number. Will the correction make it into the table at the bookstore as it stands?
6. “We’ve got so many customers,” someone says, and changes the right end of the `/arrivals` line to `.until_deploy()`. What happens?

### Answers and explanations

1. Compare `delivery` in `FEED` with the report numbers in D1. If the bookstore’s records only go up to Report 33, the page is showing the report with the highest number among them. We didn’t register the morning job to start every time someone opens the page.
2. The second message. We chose `u32` for the book count, so we can’t accept the string `"0"`. A numeric zero makes a perfectly good message saying there are no books due in. With `read` as we have it now, the first message leaves the reason `invalid type: string "0", expected u32` in the server window.
3. The server window may be showing a failure in the job. Even if nothing failed, the table won’t grow if the report has a number we already have. Check both the server window and the records in D1.
4. It’s `ORDER BY issue DESC LIMIT 1` in `src/pages/arrivals.rs`. If we sorted by the time the bookstore recorded a report, an old report that came late might come out on top.
5. For a number the bookstore has already recorded, we won’t add a second row with the same number, and the first row we took in won’t change either. We can use `ON CONFLICT(issue) DO NOTHING` because we’ve agreed to give corrections new numbers too. We’ll need to talk to the coordinator again, starting with how to tell a correction apart.
6. `hermet check --full` stops at `no method named until_deploy`, and the server won’t start either. Since `arrivals::load` takes `Shared` and reads D1 and KV, we can’t choose to keep using a copy until the next deployment. To reuse a copy, pick a number of seconds with `Cache::Ttl` and consider whether it’s OK to show the previous report for that long.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 23-1 | Dashboard | Gathers information on one screen so we can check how things stand at a glance |
| 23-1 | Scheduled job | Work we repeat at set times or intervals |
| 23-2 | `serde_json` | Package for reading and writing JSON with Serde |
| 23-2 | `serde_json::from_str` | Function that reads a string as JSON and tries to make a value of the type we specify |
| 23-2 | `worker::Error::RustError` | Way to make an error value with a string giving the reason |
| 23-3 | Cron Triggers | Signal a Worker to start a job at a set time. Cron rhymes with “on” |
| 23-3 | Cron expression | Conditions for times and dates written in a set order |
| 23-3 | Asterisk | The `*` in a cron expression that allows any value in that field |
| 23-3 | `triggers::scheduled` | Function that makes a scheduled trigger setting from a cron expression |
| 23-3 | `.triggers` | Method that passes trigger settings to a Worker together |
| 23-3 | `CURRENT_TIMESTAMP` | Here it fills in the UTC date and time when we add a row as the default value |
| 23-3 | Selecting all columns | Writing `SELECT *` to ask for every column in a table |
| 23-3 | `hermet dev cron` | Command that sends a one-time signal for a scheduled job to the running local server |
| 23-4 | `CronDeps` | Type Hermet passes to the scheduled job to give it access to D1, KV, and more |
| 23-4 | `.kv` | Method that gets a value from `bindings()` to work with the KV store we name |
| 23-4 | `get` | Method that gets ready to read from KV by taking the key we want |
| 23-4 | `text` | Method that reads the specified KV value as a string |
| 23-4 | Unit type | Rust type written `()`, handy when there’s nothing else to pass along |
| 23-4 | `shared_d1` | Method that gets the D1 registered as shared data in a form we can update too |
| 23-4 | `ON CONFLICT(issue) DO NOTHING` | Skip adding the row if the same number is already in use |
| 23-4 | `.cron` | Method that registers the function in charge of the app’s scheduled job |
| 23-5 | `#[event(scheduled)]` | Marks the function right below it to receive the scheduled signal |
| 23-5 | `ScheduledEvent` | Type that holds information about the signal, like which schedule called us |
| 23-5 | `Env` | Type for receiving settings such as where to connect when the Worker gets called |
| 23-5 | `ScheduleContext` | Type for using Worker features that come with a run of the scheduled job |
| 23-5 | `hermet::scheduled` | Function that receives the scheduled signal and calls the job registered with the app |
| 23-5 | `hermet::cached_app!` | Macro that lets us reuse the app built in the same Worker execution environment |
| 23-5 | `if let` | Way to take out the contents and do work only when a value matches a given pattern |
| 23-5 | `console_error!` | Macro that prints an error message on the side running the program |
| 23-6 | `datetime` | SQLite function that returns a date and time string shifted by the amount we specify |
| 23-6 | `AS` | Gives a name to a column with the result of a calculation |
| 23-6 | `DESC` | Sort values from highest to lowest |
| 23-6 | `LIMIT 1` | Return at most one row |
| 23-6 | `shared_kv` (`CronDeps`) | Method that gets a KV store registered as shared data in a form we can also write to |
| 23-7 | `map_err` | Method that turns the error inside into a different error only when the result is `Err` |

### On to the next chapter

Whether Tanaka or Suzuki comes in, this morning’s expected arrivals are the same. So either can come first and the bookstore has one slip ready for both of them to read.

But what if we wanted to put “Hello, Tanaka” at the top of that slip? When each person comes back to the store, how will the bookstore recognize someone who’s been here before?

Next up — Chapter 24 — How sessions work
