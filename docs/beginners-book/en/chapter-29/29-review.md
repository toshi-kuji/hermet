## Chapter 29 review — What did we count three of?

You’re helping prepare for the reading group. By the register you ask Aki, “How many copies of the notice did we ask for altogether?” Aki has the confirmation page, the print handler’s records, and the server window where another line appeared every time something arrived from the queue.

One for the window, one for the table, and one for the register. The store wanted three jobs done in all. But count the deliveries from the top of the log and you get far more than three.

### Follow just one ticket

Let’s focus on notice 8 for the table. The first time we put it in with `hermet dev queue RUN`, the first delivery wrote 8 to D1. Right there we made it fail on purpose. On the second delivery we finished the job without adding a single row.

Then we put 8 in again ourselves. To the queue this was a separate new message. To the print handler it was job 8, already done.

```text
Times submitted          2    We ran the command twice
Deliveries to handler    3    Two for the first message, one for the next
Completed rows added     1    We inserted 8 just once
```

Figure 29-13  Three different counts for the same 8

Two things together kept that bottom line at one. The store supplied the same number for the same job, and D1 allowed only one insertion for that number. If we’d assigned a fresh number the second time we ran the command, the print handler would have taken it as a different job.

### What we could afford to lose differed for 7 and 9

Both 7 and 9 ended in `Failed` at one point. The difference was what was still there at the time.

The 7 was `dropped` in the first experiment in 29-4. What got discarded was the second ticket for 7, the one we put in from the command line. The job itself was already on the completed list from when the first ticket arrived after a button click in 29-3. We lost a ticket without losing job 7. That’s why we were all right without a dead letter queue that time.

For 9 we set up the test so that the print handler could never write the number. Without a dead letter queue, once the last ticket was discarded, there’d be no trace of job 9 anywhere. So the reviewer wrote its number on the list of jobs on hold. Later we fixed the cause and put in a fresh ticket. Only after checking that this time 9 had made it onto the completed list did we remove the row from the list of jobs on hold.

```text
          Ticket lost                      Record that remained
7         Second ticket for 7              7 on the completed list
9         None (routed to another queue)   9 on the list of jobs on hold
```

Figure 29-14  We could afford to discard a ticket only if there was still a record somewhere

“Just try again” hid two questions. What exactly are we going to do again? And how do we recognize work that’s already been done in the meantime?

### We didn’t put off the receipt

In 29-1 we talked about receipts at the register. Even on the same printer, “Request received” can’t take the place of a receipt. What we worked on in this chapter was the notice for the window.

A good job to put in a queue is one where the person asking can get along without the result right then and there. For something a customer needs in hand to take home, or something that has to appear on the screen before the next action, finish the work inside the request handler and reply with the result. When deciding what to put off, think about whether the person asking can move on to their next task before you think about how fast the machine is.

### Check your understanding

1. When the browser of the person requesting a printout was directed to `/received`, how far had the front desk waited for the work to get?
2. We set `max_retries(1)`. If the first delivery failed and the next one finished the job, how many deliveries were there?
3. The first time we put 8 in, why didn’t we compare `slip.ticket` directly with 8 to make just the first attempt fail?
4. The result for `RUN` was `Failed`, but `REVIEW` showed `done`. In which table would you expect a record for 9?
5. We send a command to a real printer and immediately afterward write just one row in D1. If there’s one row for 7 in the table, can we conclude that just one sheet actually came out?
6. After removing `.await` and `?` from the front desk’s `send(&slip)`, the last line of `hermet check --full` said `No problems.` Can we use it as is?

### Answers and explanations

#### 1 How long to wait for the result of sending

We waited for the result of sending to the queue. There’s no line in `order` where we wait for the print handler to finish. And opening the confirmation page directly gets you the same HTML, so the page alone can’t prove any particular request was accepted.

#### 2 One plus one

One initial attempt plus one retry makes two deliveries in all.

#### 3 Only when we write 8

Every time the ticket arrives, `slip.ticket` is 8. We used the fact that `added` is `Some(8)` only the first time we manage to write it. The next time we find the existing row and add nothing, so we get `None`.

#### 4 What the two handlers finished

This time 9 failed before the print handler could write anything. The reviewer finished a separate job, so 9 should be in `held` and shouldn’t be in `printed` yet. Open D1 and check both tables.

#### 5 One row in D1 and one sheet of paper

We can’t tell. If things stop just after the paper comes out and before the record goes in, a redelivery might produce another copy. We’d need to check whether the actual printing destination also has a way to recognize jobs with the same number.

#### 6 Read above the last line

Don’t use it that way. Above the last line there’s a Rust warning beginning `warning: unused implementer of`. The Rust `async` work here won’t start until we wait for it with `.await`. As written, the browser gets sent to `/received` yet not a single ticket goes into the queue.

### Key terms

| First seen | Term | Memory aid |
|---|---|---|
| 29-1 | Queue | A way to hold requests and deliver them to whoever does the work later |
| 29-1 | Cloudflare Queues | Cloudflare’s queue service |
| 29-1 | Message | The contents of one item put in a queue |
| 29-1 | Producer | The side that puts tickets in the queue |
| 29-1 | Consumer | The side that receives them and does the work |
| 29-2 | `Queue` | The type representing a Binding for sending messages to a queue |
| 29-2 | Deps::queue | A method that lets a form handler or similar code get a way to send to a queue through a specified Binding |
| 29-2 | send | Here, a method for sending one message to a queue |
| 29-2 | Retry | Another attempt at something that failed |
| 29-3 | `Consumer` | The type representing the name this site gives its end of a queue it receives from. It’s separate from a Binding |
| 29-3 | triggers::queue | A function for configuring which queue delivers to which recipient |
| 29-3 | max_retries | The maximum number of retries after the first attempt |
| 29-3 | QueueDeps | A type that gives the function receiving a ticket the tools to use D1 and other services |
| 29-3 | `Retry` | The type for asking for another attempt when a job couldn’t finish |
| 29-3 | Batch | A group received all at once |
| 29-3 | `#[event(queue)]` | A setting for receiving a queue delivery in the function immediately below it |
| 29-3 | QueueBatch | The type representing the bundle of messages just delivered |
| 29-3 | Context | A type bringing together features available to the Worker for this invocation |
| 29-3 | hermet::queue | A function that calls the registered recipient for each message in a batch, one at a time |
| 29-3 | consumer | A method connecting the recipient name and the function that handles one ticket |
| 29-4 | hermet dev queue | A command to send one message to a local site’s consumer and wait for the result |
| 29-4 | At-least-once delivery | A guarantee of at least one delivery that allows the same message to arrive two or more times |
| 29-4 | Idempotence | Getting the same intended result whether the same request runs once or many times |
| 29-4 | ON CONFLICT … DO NOTHING | SQL that skips an insert when a row with the same value already exists |
| 29-4 | RETURNING | SQL that asks for values from a row actually added |
| 29-4 | first | A method that takes one value from the first row of a result |
| 29-4 | Retry::because | A function that makes a Retry with a message explaining why another attempt is needed |
| 29-5 | Dead letter queue | A queue that receives messages whose work couldn’t finish in the allotted attempts |
| 29-5 | dead_letter_queue | A method that sets the destination queue for messages that have used up their retries |

### On to the next chapter

At the end of the reading group, Tanaka finishes a long story. By the window, Suzuki has just closed a collection of poetry. In front of them both is the same page at Hidamari Books. Below “Books we’ve read together: 7” there’s a button labeled “I finished a book.”

In this chapter, when a ticket with the same number arrived twice, we skipped the second one. This time things are a little different. Two people each clicked once, almost simultaneously. The words that arrive are the same, “I finished a book,” but there’s one book for Tanaka and one for Suzuki. We’d like to count both and get to 9. Can we count every book without losing one reader’s contribution?

Next up — Chapter 30 — Sharing state across users
