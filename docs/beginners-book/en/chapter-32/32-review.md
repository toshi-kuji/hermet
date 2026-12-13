## Chapter 32 review — Another call about number 71

“You’re the one who asked about getting the same book for your little sister at last week’s reading group, right? We heard it came in twice yesterday.”

It felt perfectly natural for Aki to say “twice.” Yet we actually got three notifications from the warehouse about *Rust for Beginners*. How could Aki say it was twice?

### Line up the two numbers again

| In order from the warehouse | Notification ID | Book number | New row at the store |
|---|---:|---:|---|
| Midday shipment | 71 | 1 | Notification 71 |
| Another call about the midday shipment | 71 | 1 | None |
| Evening shipment | 72 | 1 | Notification 72 |
| Next morning’s shipment | 73 | 2 | Notification 73 |

First came the signature check, then the bookstore’s check of the numbers. For a message that passed both, we used the notification ID to tell if it had come in before. Look at just the first three messages (for *Rust for Beginners*). The book number was 1 for all three and the response to the warehouse was `200` every time. Even so, we recorded a new arrival only twice. The number that mattered to the bookstore was how many distinct notification IDs arrived. Counting messages or looking at the book number wouldn’t tell us that.

There’s one question Aki still can’t answer. “So if I come over now, can I buy a copy for my sister?”

These notifications can’t tell us how the books sold after they came in. What news we need depends on the question we’re asked. Start by thinking about what the records you have at the store actually represent. That’s why we chose the heading “Arrival notices” over “Inventory” for the board in 32-1. The arrival notification table tells us books came in, but it can’t tell us how many are on the shelf right now. Aki’s honest answer is still “Let me check for you.”

### Check your understanding

1. Suppose nobody opened the bookstore’s notice board until the store opened in the morning. Who receives an arrival notification from the warehouse?
2. We changed one character in the body of notification 71 to make it notification 72. Both numbers are fine for the store to accept, so why did we get `400`?
3. Once we know the signature matches, can we go ahead and put any book number up on the board?
4. If even the next shipment of the same book gets treated as a repeat of the same notification, which number would you want to take another look at?
5. Why did we answer the same notification with `200` both times? How many lines will appear on the board afterward?
6. Even with `Cache::None`, the browser still showed the same two lines when a new shipment came in. What exchange hadn’t happened yet?
7. Suppose someone copied a message on its way from the warehouse to the store. The next week that person sends the same body and the same signature to the store. What happens in the signature check? Does the board get a new line?
8. The warehouse terminal gets `500 Internal Server Error` and the store terminal says `the signing secret (ARRIVAL_KEY) is not configured`. Where do you check?

### Answers and explanations

#### 1 Why it arrives even when the shopkeeper’s screen is closed

The bookstore’s program receives it. The warehouse sends `POST /arrival` to the store independently of the shopkeeper’s browser. In our local exercise, the server running under `hermet dev` receives it. While the server is stopped, that endpoint is down too. In a deployed store, a Worker runs on Cloudflare when the notification arrives and takes the message. Nobody needs to keep a server running.

#### 2 Matching a number with its signature

We changed the body but left the signature made from notification 71's body attached. The values at the Gate didn’t match, so the message never reached the store’s `receive`.

#### 3 What the bookstore checks

No. The store decided which notification IDs and book numbers it could handle. When they fit the rules, we put up the title the store chose.

#### 4 When the same book arrives twice

Check which number you used as the primary key. The book number stays the same across shipments. We tell them apart by the notification ID the warehouse assigned to one arrival.

#### 5 One arrival, two successful messages

In both cases we have the arrival on record. The second time the row is already there, so we can report success as is. Just one line for notification 71 appears on the board. What the warehouse wanted to know was “Does the store have this arrival on record?” Getting the same answer the second time saves the warehouse another retry.

#### 6 A page left open

The browser hasn’t asked for `GET /board` since the shipment came in. To update what was on the screen, we reloaded and got a newly built page.

#### 7 A copy of a message

The signature matches. There’s no time check in `Verify::hmac_sha256`, so a copied message can be resent any number of times without knowing the key. We called that a replay attack. Even then, the board gets no new line because the table already has a row for that notification ID and `ON CONFLICT(id) DO NOTHING` leaves it alone. Delete the old row from the table and you lose that protection too.

#### 8 A bookstore that can’t read its key

Since the store can’t read the key, it can’t verify any messages and turns them all away with 500. We see `ARRIVAL_KEY` in parentheses in the log, so the two names in `Verify::hmac_sha256` in the manifest are in the right order. If we’d reversed them, we’d see `X-Arrival-Signature` here. That leaves the store’s local settings. Check that `.dev.vars` is in the same folder as `Cargo.toml`, that the filename is spelled correctly, and that the name to the left of the equals sign is `ARRIVAL_KEY`. After fixing it, restart the server and look for `.dev.vars: ARRIVAL_KEY` below `Ready:`.

### Key terms

#### Notification agreements and tools

| First seen | Term | Memory aid |
|---|---|---|
| 32-1 | Webhook | A way for another service to tell you when something happens by sending a request to an agreed URL |
| 32-1 | Notification ID | An identifier the sender assigns to tell one event apart from others |
| 32-1 | curl | A tool that can send HTTP requests and more from the terminal |
| 32-1 | Shared key | A value two parties share and keep secret from everyone else |
| 32-1 | Signature | Here, a value for comparison made from a message body and key, then attached to the notification |
| 32-1 | HMAC-SHA256 | One method of making a value for comparison from a shared key and a message |

#### How Hermet receives notifications

| First seen | Term | Memory aid |
|---|---|---|
| 32-2 | WebhookBody | The type for receiving a notification body after the signature check |
| 32-2 | WebhookDeps | A type for using the database and other resources from the function that receives notifications |
| 32-2 | body.json() | A method that reads the notification body as JSON and turns it into a value of the specified type |
| 32-2 | &#124; | In match, take the same action for a match on either side |
| 32-2 | .dev.vars | A local file for named values to use with hermet dev |
| 32-2 | .webhook() | A method to register a notification endpoint with the app |
| 32-2 | Webhook::at | Brings together a path, a way to check a signature, and a function to call after verification |
| 32-2 | Verify::hmac_sha256 | Sets up a signature check with HMAC-SHA256 |

#### The warehouse terminal

| First seen | Term | Memory aid |
|---|---|---|
| 32-3 | Hexadecimal notation | Writing numbers using 0 through 9 and a through f |
| 32-3 | &#92; | Here, a sign at the end of a line that the same command continues on the next one |
| 32-3 | -i | Tells curl to show the first line and headers of the response too |
| 32-3 | -H | Tells curl to add an item to the request headers |
| 32-3 | --json | Tells curl to send the specified text as a JSON body in a POST (since curl 7.82.0) |
| 32-3 | application/json | The media type for JSON |
| 32-3 | --data-binary | Tells curl to send the text exactly as given as the body of a POST |
| 32-3 | Content-Length | Here, a header that tells us how many bytes are in the response body |
| 32-3 | Replay attack | Resending a valid message as is to try to get it accepted again |

#### Optional signature calculation

| First seen | Term | Memory aid |
|---|---|---|
| 32-4 | printf | A command that outputs text in a specified format |
| 32-4 | &#124; in the terminal | Passes the output of the command on the left to the command on the right as input |
| 32-4 | OpenSSL | A tool for calculations involving cryptography and signatures |
| 32-4 | dgst | Asks OpenSSL to calculate a value for comparison from its input |
| 32-4 | -sha256 | Selects SHA-256 for the calculation in OpenSSL |
| 32-4 | -hmac | Asks OpenSSL to calculate an HMAC with the following value as the key |

### On to the next chapter

This chapter’s board was a page we built by reading the latest rows at the bookstore just when someone asked for it. Both the notification from the warehouse and the customer’s “Can I see it?” had to reach the store before they could get an answer.

What about a morning when the request can’t reach the bookstore? One rainy morning, while getting ready to open up, Aki tries to open the usual manual. The store’s connection is acting up and there’s no response to a request for a new page.

Aki can ask about the latest arrivals later when the connection’s back. But the instructions for wrapping books on a rainy day are something to check before opening, right now. Next we’ll pick out pages that will come in handy later if we keep them on our computer while we’re connected.

Next up — Chapter 33 — Building a site that works offline
