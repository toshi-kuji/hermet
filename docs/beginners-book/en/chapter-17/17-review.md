## Chapter 17 review — How far did we follow one message?

Hinata wrote “What time does the reading group start?” and went on to the thank-you page. Wouldn’t it be a relief if Aki at the store said, “Got it! I’ve read it.”?

Who can say “Got it!” in this chapter?

When we opened the record for one message locally, we could check that both the name and the question were there. But inside the file it said `"sent": false`. We didn’t actually send a single email out from our fictional front desk.

### Trace where one message goes

In our finished `notice`, there were several forks in the road before the bookstore’s front desk got to ask for a notification. When there’s trouble, let’s find out how far we got.

| What happened locally | POST response | New notification records | Where to check first |
|---|---|---|---|
| A field was missing or over its character limit | 422 | None | The fields and instructions that came back |
| We put a recipient we hadn’t allowed on a notification | 500 | None | The “Could not request notification” line in the terminal and how the recipient in the program matches the configuration |
| We went over the count set at the entrance | 429 | None | The `over the limit of BRAKE` line in the terminal, which entrance we counted at, when we started, and how many we counted |
| We accepted the form and directed the browser to the thank-you page | 303 | One | The filename in the terminal and the contents of that message |

These are examples we checked locally. It’d be too quick to conclude that `500` always means the recipient is wrong, for example. Stopping at the `?` where we get `MAIL` also gives us a 500. The customer sees just one short line on screen, so we’ll read the reason in the server log. Look at what comes after `Could not request notification` before going back to the front desk code or `cloudflare.rs`.

Did you also notice that for the last three rows of the table the rightmost column always gives us somewhere to look on the store’s side? Only in the first row, where editing the form is enough, do we show the reason on the customer’s screen. The rest of the time we just give the customer a short message about what happened. The store reads why it happened in the logs and records. When something goes wrong, think separately about who saw what on which screen and what the store has left to look at.

Letting the staff read the name and question a customer wrote later means keeping text we need to handle with care in a message. Stick to made-up details both in the files you use locally and when you show someone your screen.

### Check your understanding

1. Since the name field said “Hinata,” can we change the sender of the email to Hinata?
2. We wrote the owner’s address in both `cloudflare.rs` and `contact.rs`. What job does each do?
3. The browser said “Form accepted” and the file on our computer said `"sent": false`. Did the exercise fail?
4. In the same minute, you send a question with the field blank, then one properly filled in. You reload the thank-you page twice and then send your next question. How many new message records do you get altogether at the local bookstore?
5. We checked a limit of two per minute locally. Can we use it as is for reading group reservations where we accept only the first two people, wherever they ask from?

### Answers and explanations

1. All we know is the name written on the form. Use the front desk address the bookstore manages as the sender and put the name as written in the body. We haven’t collected any contact information on this form for replying to Hinata.
2. In `cloudflare.rs` we limit the destinations we can use. In `contact.rs` we specify where this particular message is going. If it’s outside what the bookstore allows, we won’t get a message record even locally. We’ll get 500 back and the terminal will show a line giving the reason, starting with “Could not request notification.”
3. Everything went as planned. Instead of sending mail out, `hermet dev` recorded the contents of a message. We haven’t checked the setup of a real sending domain or destination, or receipt at the other end.
4. One. Even a blank field got through the entrance once, and the valid question was the second time. Just reading the thank-you page adds neither to the count nor to the notifications. The last question gets `429` and can’t go through this time.
5. No. The number of times someone comes in and the number of successful submissions are different. On the real Cloudflare service, counts are approximate and separate for each location. And reaching the end of the time period doesn’t free up seats already reserved. We need a record that lets us check which seats are taken and reserve a spot in the same way whoever asks. Hermet’s `Limit::exact` is a limit that enforces a number by keeping the count in a database. We can use it once we’ve set up a database.

### Key terms

| First seen | Term | What to remember |
|---|---|---|
| 17-1 | Email notification | An email that automatically tells a chosen recipient about an event such as accepting a submission |
| 17-2 | Binding | Connects a feature available to a Worker with a name for calling it in the configuration |
| 17-2 | Cloudflare Email Service | Cloudflare’s service for sending mail and handling incoming messages |
| 17-3 | Constant | A value we give a name and use unchanged in the program. Declare it with `const` |
| 17-3 | `Email` (type) | Represents a name bound to the ability to send email |
| 17-3 | `.destination_address()` | Limits delivery to one recipient |
| 17-3 | `.allowed_sender_addresses()` | Lists addresses we can use as senders |
| 17-3 | `.env()` | Method that binds a named feature to a Worker |
| 17-3 | `hermet::bindings!` | Macro that makes names chosen in the configuration available as typed names in the program |
| 17-4 | `SendEmailBuilder` | Tool for making an email by putting together the sender, recipient, subject, body, and other details |
| 17-4 | `send_with_builder` | Method for asking to send an email we’ve put together |
| 17-4 | `if let` | Enters the braces only when a value matches a given pattern |
| 17-4 | `Reject::Internal` | Hermet value that returns 500 and writes the reason in parentheses only to the server log |
| 17-4 | 503 | Status code for being unable to respond right now due to a temporary overload or maintenance. We didn’t choose it in this chapter |
| 17-5 | Email Sending | Feature in Cloudflare Email Service for sending email from a program |
| 17-5 | Sending domain | Name prepared for sending mail and used to the right of the @ in the sender’s address |
| 17-5 | Verified destination address | An address registered on the account and verified using email that arrives there |
| 17-7 | Rate limiting | Keeping down the number of requests accepted in a given period |
| 17-7 | Rate Limiting | Cloudflare feature that counts calls in a period and tells the Worker whether to go ahead |
| 17-7 | `RateLimit` (type) | Represents a name bound to Rate Limiting |
| 17-7 | Namespace | Number distinguishing the group in which Rate Limiting keeps track of counts |
| 17-7 | `.per_route()` | Counts requests together at a single entrance such as the same form |
| 17-7 | 429 | Status code telling us there have been too many requests to accept this one now |

### On to the next chapter

When we started `hermet dev`, the message about `BRAKE` said `in memory`. We counted trips through the front desk in the server’s memory, so stopping it cleared the count. The notification records, meanwhile, stayed in files inside `.hermet`. But those too were something `hermet dev` wrote to help us practice locally. We won’t get those records at the bookstore in production.

What about information on books? So far, every time we’ve corrected a title, we’ve had to rewrite the program and build it again. What if the staff ask to be able to add the title and price one book at a time whenever a new book comes in?

We’d like a place where we’ll find the same thing even tomorrow, whoever opens the bookstore. In the next chapter we’ll start by choosing which details to keep about one book.

Next up — Chapter 18 — Database basics
