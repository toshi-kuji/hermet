## Chapter 30 review — One more book for the group

Tanaka’s long story and Suzuki’s collection of poetry both made it into this morning’s reading group total. Different books, different seats. Aki doesn’t even know who clicked first. But when Aki opens the page after both readers have clicked, there’s the total for the morning.

### Where a click goes

There’s no field for the current count on the button we made in `bookshop/counter`. Let’s retrace the path a request to add one took through the bookstore.

| Where | What it decides |
|---|---|
| `src/pages/home.html` | The button sends a POST to `/add` |
| `src/manifest.rs` | `home::add` handles the form |
| `src/pages/home.rs` | Pass POST to `call` to add a book, GET to read the count for display |
| `cloudflare.rs` | Make the `Tally` namespace available through `COUNTER` |
| `call` in `src/tally.rs` | Choose the one object named `morning` in the namespace and pass it the request |
| `fetch` in the same file | Read `count` for the morning group. Only for POST, add one and write it back |

Once the write finishes, the browser where you clicked asks for the page again. The number that goes on the page is the one it finds when it reads again.

The bottom two rows of the table happen entirely inside the store. The request `call` makes reaches the `morning` instance of `Tally` without going out on the internet. Whether you click in Tokyo or Osaka, the same name picks out a single recipient, and all the requests go there.

### What changes, and on whose screen?

Let’s add this chapter’s row to the table we started in Chapter 12 and extended in Chapter 19.

| Counter | Whose screen? | What changes? | Where’s the count? |
|---|---|---|---|
| Chapter 12 — Counting button | Only the tab where the person clicked | The displayed book count for the box whose button they clicked | Just a variable in that tab. It never reaches the server, the next tab, or even the same tab after reloading |
| Chapter 19 — Done button | The person who clicked sees it on returning to the list. Other tabs and other people see it when they reopen the page | The list of unfinished tasks and the count of completed tasks | The `tasks` table in D1. You get the same count whichever tab you reopen it in, even after restarting the server |
| Chapter 30 — Shared counter | The person who clicked sees it on returning to the home page. Other people see it when they reload. Each sees the total at that instant | “Books we’ve read together” for the morning reading group | The storage of the one `Tally` we chose by the name `morning` (key `"count"`). However many people click at once, each request adds one, and every screen reads the same single count |

Compare the “Whose screen?” column with Chapter 19. It’s almost the same. The person who clicked sees the new count when they get back and everyone else sees it when they reopen the page. The change is in the rightmost column. In Chapter 19 we rewrote a separate row for each task. Here several people change the very same number. In 30-5 we used two screens and a test with 20 POSTs to check that we still didn’t lose a single book.

We have some unfinished business in the second half of “Whose screen?” Even now, people who wait with the page open won’t see a change until they reload. We’ll add the last row to this table in Chapter 31, when we get the news to them before they ask again.

### Check your understanding

1. Two screens both say 7 books. If both people send “Make it 8” at the same time, we’ll lose one book even if the person keeping count takes the requests one at a time. What should the two readers ask for?
2. You want to keep the evening group’s count separate, so you change the heading on the screen to “Evening reading group.” If you finish a book and click now, which count goes up?
3. You get an error trying to read the value of `count` from the morning group’s storage. Is it OK to start from zero this time and record the next book as the first?
4. You’d like to add a step that waits for an answer from another store after reading the total and before writing it. If two people click at once, what do you need to reconsider?
5. You start with 10 books. After a click each on the left and right, both screens show 12. Can you say “Nobody saw 11 first, so one of them must have clicked twice”?
6. Someone finishes a book and clicks twice for that same book. Can we spot the second click with what we have so far?
7. At the deployed bookstore, two people taking part in the morning reading group on the page click at the same time, one in Tokyo and the other in Osaka. Could they end up counting separately, each with a `Tally` for the morning group at a nearby data center?

### Answers and explanations

#### 1 A total and an operation

Each should ask to “Add one.” The recipient reads, adds, and writes in one uninterrupted sequence using the same storage. If both readers worked out 8 on their own, even with a person taking one request at a time in order, both requests would end up writing 8. Changing the arrival order can’t help. We’d lose a book every time.

#### 2 The label on the screen and the group name

The morning count goes up. The words in the heading have no say in which object we choose. We’re still passing `morning` to `get_by_name`.

#### 3 When a read fails

No. There may well be an earlier value that we just couldn’t read. Use zero when the read succeeds and tells you there’s no value for that key.

#### 4 Where you wait matters

You’d be waiting for another answer between reading and writing your own storage. If another request gets through in that time, the number you jotted down could go stale. If you need to ask another store, for example, see if you can get that out of the way first and read the count just before you’re ready to write it back.

#### 5 How both people can see the same total

No. Both additions may have finished by the time either person came to read the number. If both still say 12 after reloading, that’s consistent with adding two books to 10.

#### 6 A second request for the same book

We can’t tell. What arrives from the button is a request to add one. We don’t record who finished which book here.

#### 7 Just one, wherever you call from

No. The name `morning` in the same namespace selects just one object across all of Cloudflare. There’s no nearby copy as there can be with a cache or KV. That one object is set up near the place that first requested it, so a request from someone clicking far away travels a little farther before it counts. We give up a little speed to put just one person in charge of counting.

### Key terms

#### Keeping groups separate and protecting updates

| First seen | Term | Memory aid |
|---|---|---|
| 30-1 | Race condition | Jobs competing for the same thing overlap and the outcome can depend on their order |
| 30-1 | Lost update | A write based on an old value wipes out an earlier change |
| 30-2 | Durable Objects | A Cloudflare feature that gives work and dedicated storage to an object you can call by name |
| 30-2 | Durable Objects class | A definition of the work that Durable Objects of the same kind do |
| 30-2 | Durable Objects namespace | The range within which a name picks out one object |
| 30-4 | Trait | Rust’s way of grouping promises you want different types to keep |
| 30-4 | impl | The word that starts a block describing how a type does its work |
| 30-4 | Self | A name for the very type whose work you’re writing |
| 30-4 | `&self` | A way of borrowing the instance asked to do the work |

#### Choosing a destination and keeping a record

| First seen | Term | Memory aid |
|---|---|---|
| 30-2 | .storage | Sets the storage method for each Durable Object in the class |
| 30-2 | `#[durable_object]` | Makes this type available to the Worker as a Durable Objects class |
| 30-2 | State | A type passed in to give access to the current Durable Object’s own storage and other resources |
| 30-3 | durable_object on Bindings | A method to get a Durable Objects namespace from the specified binding |
| 30-3 | get_by_name | A method to get a way to call one object selected by name in the namespace |
| 30-3 | status_code | A method to read the status code of the response you received |
| 30-3 | text on Response | A method to read the response body as a string |
| 30-3 | new on a Durable Object | A function the Worker calls to get the object ready to work |
| 30-3 | fetch on a Durable Object | A function that takes one request and prepares a response |
| 30-4 | storage() | A call that gets a value for reading and writing this Durable Object’s own storage |
| 30-4 | storage.get | A method to read the value for a key from the object’s own storage |
| 30-4 | saturating_add | A method that stops at the limit if the sum would go beyond the type’s range |
| 30-4 | storage.put | A method to write a value to the object’s own storage under a given key |

#### The round trip of a request

| First seen | Term | Memory aid |
|---|---|---|
| 30-1 | Method | The Worker type for an HTTP method such as GET or POST |
| 30-1 | Bindings | The Hermet type for looking up bindings by name |
| 30-3 | Request | The Worker type for a single request |
| 30-3 | Request::new | A function to make a request from a URL and a method |
| 30-3 | fetch_with_request | A method to pass a request to the chosen Durable Object and get a response |
| 30-4 | req.method() | A call that gets the method of the incoming request |
| 30-4 | Response | The Worker type for a single response |
| 30-4 | Response::ok | A function that takes a body and makes a 200 response |

#### Reading the settings

| First seen | Term | Memory aid |
|---|---|---|
| 30-2 | .export_name | A method that sets the name of the class to use for that binding |
| 30-2 | .exports | A method that registers together the things the Worker makes available by name |

### On to the next chapter

The reading group is still going. Suzuki has finished a second, shorter book first, added it to the count, and is watching the screen. Has Tanaka finished yet too? Suzuki tries reloading. The count has gone up by one since the last look. But until that reload, Suzuki had no way of knowing when it went up.

If you’re sitting across from each other, all it takes is “I’m done!” We’d like to get those words across even from far apart, without waiting for the other person to ask again. Next we’ll give everyone in the reading group a way to talk to each other.

The chat room we’ll make next chapter actually runs on a Durable Object too. Hermet takes care of keeping track of who’s connected, so you won’t need to write a class like `Tally` yourself. We’ll still gather everyone in one place. This time we’ll send words back out from there to screens that are still open.

Next up — Chapter 31 — Communicating in real time
