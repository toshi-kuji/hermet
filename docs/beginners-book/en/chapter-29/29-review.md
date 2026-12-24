## Chapter 29 review — What did we count three of?

While preparing for the reading group, you ask Aki by the register how many notices were requested in total. Aki has the acceptance page, the D1 completion table, and the server log that adds a new line on every queue delivery.

The store wanted three print jobs—window, table, and register. Yet counting delivery lines in the server log gives far more than three. This review summarizes how to interpret those counts and the design decisions behind asynchronous queues.

### Enqueue count vs. delivery count vs. completed rows

Tracing ticket `8` in 29-4 illustrates three distinct counts. On the first `hermet dev queue RUN`, delivery 1 wrote `8` to D1 and intentionally failed; delivery 2 skipped the duplicate insert and succeeded. Running the command a second time created a brand-new queue message, which the Consumer recognized as already recorded and finished in one attempt.

```text
Times submitted          2    We ran the command twice
Deliveries to handler    3    Two for the first message, one for the next
Completed rows added     1    We inserted 8 just once
```

Figure 29-13  Three different counts for the same 8

Two choices kept completed rows at 1: using a consistent business key (`ticket = 8`) for the same job, and enforcing idempotent writes with a D1 primary key plus `ON CONFLICT DO NOTHING`.

### Comparing dropped messages vs. DLQ recovery

Both `ticket = 7` and `ticket = 9` ended in `Failed`, but the impact of losing a message differed:

- **`ticket = 7` (29-4)**: The `dropped` message was a duplicate re-submission; `7` was already persisted in `printed` from 29-3, so no job was lost.
- **`ticket = 9` (29-5)**: Every attempt failed before writing to D1. Without a DLQ, discarding the message would lose all trace of job `9`. Routing it to the DLQ (`bookshop-review`) and recording it in `held` via `REVIEW` enabled investigation, replay, and recovery.

```text
          Ticket lost                      Record that remained
7         Second ticket for 7              7 on the completed list
9         None (routed to another queue)   9 on the list of jobs on hold
```

Figure 29-14  We could afford to discard a ticket only if there was still a record somewhere

Retry design always pairs two questions: what will be re-executed, and how will already-completed work be detected?

### Criteria for synchronous vs. asynchronous processing

As contrasted in 29-1, even using the same printer, the window notice is deferred to a queue while a register receipt stays synchronous.

Use a queue when **the requester can move on to their next task without waiting for the final output**. If the user needs the result immediately to leave or proceed to the next screen, complete the work synchronously inside the request handler.

### Check your understanding

1. When the browser is redirected to `/received` after submitting the print form, how far has the Producer (`order`) waited?
2. With `max_retries(1)`, if the first delivery fails and the next delivery succeeds, how many total deliveries occurred?
3. In 29-4, why did the experiment check `added == Some(8)` instead of `slip.ticket == 8` to fail only on the first attempt?
4. When `RUN` ends with `Failed` and `REVIEW` logs `done`, which D1 table should contain `ticket = 9`?
5. If a Consumer calls a real printer API and then inserts one row into D1, does having one row for `7` in D1 guarantee only one sheet was printed?
6. After removing `.await` and `?` from `send(&slip)` in `order`, `hermet check --full` ends with `No problems.` Is this code safe to use?

### Answers and explanations

#### 1 Wait only for queue enqueue confirmation

`order` awaits only `ctx.queue(JOBS)?.send(&slip).await?`. It never awaits Consumer completion. Furthermore, `/received` is static HTML accessible directly by URL, so displaying it alone does not prove a specific job was enqueued.

#### 2 Two deliveries total (1 initial + 1 retry)

One initial delivery plus one retry equals two deliveries in total.

#### 3 To fail only on the attempt that inserted the row

`slip.ticket` is `8` on every delivery, which would fail every retry. Checking `added` from `ON CONFLICT DO NOTHING RETURNING ticket` yields `Some(8)` only when the row is newly inserted and `None` on the retry, simulating a post-write failure that converges on retry.

#### 4 In `held`, and not in `printed`

`RUN` failed before writing to D1, and `REVIEW` processed the DLQ message to completion, so `9` is recorded in `held` and absent from `printed`.

#### 5 No

If execution stops after the printer API call and before the D1 insert, a retry can call the printer API a second time. Ensuring single execution of external side effects requires idempotency keys or status queries on the external API.

#### 6 No

Above the final line, the Rust compiler emits `warning: unused implementer of Future`. Because Rust futures do nothing until awaited, the browser redirects to `/received` without enqueueing any message.

### Key terms

| First seen | Term | Summary |
|---|---|---|
| 29-1 | Queue | A mechanism that holds messages and delivers them asynchronously to Consumers |
| 29-1 | Cloudflare Queues | Cloudflare’s managed queue service |
| 29-1 | Message | One unit of data placed into a queue |
| 29-1 | Producer | The side that enqueues messages |
| 29-1 | Consumer | The side that receives and processes messages |
| 29-2 | `Queue` | Binding type for sending messages to a queue |
| 29-2 | `ctx.queue(...)` | Method to obtain a queue sender from a configured Binding |
| 29-2 | `send` | Method to enqueue one message |
| 29-2 | Retry | Automatic redelivery of a failed message |
| 29-3 | `Consumer` | Trigger identifier type for receiving from a queue (not a Binding) |
| 29-3 | `triggers::queue` | Function configuring queue-to-Consumer delivery |
| 29-3 | `max_retries` | Maximum number of retries after the initial delivery |
| 29-3 | `context::Queue` | Type of the context received by a Consumer (`ctx.bindings()` gives access to D1 and others) |
| 29-3 | `Retry` | Error type returned by a Consumer to request redelivery |
| 29-3 | Batch | A group of messages delivered together from a queue |
| 29-3 | `#[event(queue)]` | Worker entry point attribute for queue deliveries |
| 29-3 | `QueueBatch` | Type representing a delivered batch of messages |
| 29-3 | `Context` | Execution context passed to a Worker invocation |
| 29-3 | `hermet::queue` | Function dispatching batch messages one by one to registered Consumers |
| 29-3 | `consumer` | Manifest method linking a Consumer identifier to its handler function |
| 29-4 | `hermet dev queue` | CLI command that sends one message to a local Consumer and waits for the result |
| 29-4 | At-least-once delivery | Delivery guarantee where messages arrive at least once and may arrive multiple times |
| 29-4 | Idempotence | Property where running an operation once or multiple times yields the same final state |
| 29-4 | `ON CONFLICT ... DO NOTHING` | SQL clause that skips insertion when a unique constraint conflict occurs |
| 29-4 | `RETURNING` | SQL clause returning columns from actually inserted or updated rows |
| 29-4 | `first` | Method extracting a column value from the first row of a query result |
| 29-4 | `Retry::because` | Function constructing a `Retry` with a reason string |
| 29-5 | Dead Letter Queue (DLQ) | Destination queue for messages that exhaust their retry limit |
| 29-5 | `dead_letter_queue` | Trigger method specifying the DLQ name |

### On to the next chapter

In this chapter, you skipped duplicate messages carrying the same request number to ensure idempotence. In the next chapter, you will handle the opposite problem: **counting concurrent updates from multiple users without losing a single click**—such as Tanaka and Suzuki clicking “I finished a book” at the same time—using Durable Objects.

Next up — Chapter 30 — Sharing state across users
