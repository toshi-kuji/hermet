## Appendix I — Choosing Cloudflare services

“I’d like to store some information about our books. Would D1 work?” If Aki asked you that, try asking what comes next. “I want to read a line about today’s feature in the morning.” “I want to find a book by title.” “I want to send someone a cover image.” One book, three different jobs.

Use this appendix to look up the jobs we encountered at Hidamari Books. You can pick different options from different rows for a single website.

### Start with what you want to do

| What the bookstore wants | Where to start | A clue to the choice | Where we built it |
|---|---|---|---|
| Give everyone the same reading material | [Workers Static Assets](https://developers.cloudflare.com/workers/static-assets/) | You can settle on the contents and location when you publish. | Chapters 9 and 36 |
| Build a page with information available when someone opens it | [Workers](https://developers.cloudflare.com/workers/) | You want to run a program when a request arrives. | 1-6, Chapter 10 |
| Search by title and sort by the order books were added or by other criteria | [D1](https://developers.cloudflare.com/d1/) | You keep rows and columns in tables and select what to read with SQL. | Chapters 18–19 and 35 |
| Read a notice at the entrance by a known name | [Workers KV](https://developers.cloudflare.com/kv/concepts/how-kv-works/) | You know the key and can live with seeing an older value for a little while. | Chapter 21 |
| Replace covers without changing the bookstore program | [R2](https://developers.cloudflare.com/r2/objects/) | You want to keep images and other files under keys you choose. | Chapter 22 |
| Sort out incoming information at the same time every morning | [Cron Triggers](https://developers.cloudflare.com/workers/configuration/cron-triggers/) | You want the time of day to start the work. | Chapter 23 |
| Accept a request now and leave the time-consuming work for later | [Queues](https://developers.cloudflare.com/queues/reference/delivery-guarantees/) | You want to hand off one job at a time for delivery to a consumer. | Chapter 29 |
| Give each reading group a shared count or chat room | [Durable Objects](https://developers.cloudflare.com/durable-objects/) | Everyone using the same name should reach the same object. | Chapters 30–31 |
| Send a confirmation or verification code by email | [Email Sending](https://developers.cloudflare.com/email-service/api/send-emails/workers-api/) | A Worker sends mail from a specified sender. | Chapters 17 and 25 |
| Reduce bursts of repeated requests at the entrance | [Rate Limiting](https://developers.cloudflare.com/workers/runtime-apis/bindings/rate-limit/) | You want an early check on how often requests from the same source, for example, arrive at one location. | 17-7, 25-7 |

The first entry, **Workers Static Assets**, is Cloudflare’s way to publish HTML, CSS, images, and similar files alongside a Worker and serve them to browsers. At Hidamari Books, candidates include the six dictionary pages generated at build time and the illustrations we put together with them. The version we served to a browser in the exercises ran locally.

### If you’re saving information, how will you read it next?

| Decision | D1 | Workers KV | R2 | Durable Objects |
|---|---|---|---|---|
| What do you specify to retrieve it? | A table and criteria for the rows and columns you want | A namespace and key | A bucket and key | A namespace and, for example, the name of the object you’ll work with |
| What goes together at the bookstore? | A row for one book, or a book and member pair | Today’s notice | One cover image | One reading group’s counter |
| What do you check first if changes overlap? | Can you test the condition and update in one operation? | Could another write arrive while the previous value is still visible? | Do other pages use the picture under that same key? | Do requests for the same number reach the same object? |
| What might prove awkward? | Serving large numbers of big images | Deciding who got the last seat | Filtering books by both author and price | Totals across all rooms with conditions on what to count |

Treat the last row as a hint about design. If you’re asked to do that job often, it may be worth bringing in another service or rethinking how you divide up the information. Those jobs may still be possible with your original choice.

#### Adding a cover

Suppose each book gets an author, a price, and a cover image. We want to filter by author and put the least expensive books first, which gives D1 a job to do. We may replace the covers independently and want to retrieve one picture at a time, so R2 is a candidate too.

```text
Request     Cover for book 1
                    ↓
D1          Row in books with id 1
                    ↓ Read the value of cover_key
R2          shared/morning.png in COVERS
                    ↓
Response    One picture of a sunrise
```

Figure I-1  Choosing a book and serving the picture we chose for it

Changing the cover key won’t automatically replace the cached picture a browser already has. Check the image URL, how long the cached copy lasts, and whether any other books use the same file.

The dictionary illustrations are images, too, but we settled on them when we put together that edition. You can start with a local `public` or `static` folder. The file format alone gives you little reason to choose R2.

#### Everyone needs the corrected notice right away

You’ve changed the notice to “This week we’re featuring travel writing.” The person beside you still sees short story collections. How long can that person go on seeing the old line before it causes trouble?

With KV, a new value written in one location may take time to show up in others. Even an earlier result saying a key was missing can linger for a while. And if a cached copy of the HTML was used, the page might never have consulted KV this time.

“We’ve switched from short stories to travel writing” and “We’ve had to close early today” each fit on one line. Chances are they can tolerate very different delays. If a delay matters, first revisit where the page reads from and how long an old page can stay in use. Switching to D1 alone can’t guarantee that every screen will change immediately.

What you can choose on the Hermet page is how to reuse a copy of the shared HTML. The `Cache::None` on the notice page in Chapter 21 still allows a copy to be made. It asks for a fresh check with the bookstore program every time before using that copy. That can cut the delay caused by the HTML copy. It still takes KV time to get the new value to distant locations. Separating those two delays was the point of the diagram in Section 21-6.

#### When there’s just one seat left

It’s easy enough for two people to see the same number, “One seat left.” The question is whether we can tell both of them they got the seat when they apply.

If D1 keeps the count, consider whether you can decrease it in the same operation that checks that seats remain, then report success only to the one request that actually changed it. If you want one place to handle all the work for a reading group, send requests for that group to the same Durable Object. Think about how to keep other work from slipping in between checking availability and recording the booking.

Whichever you choose, if you leave reading the count and claiming the seat as separate steps, things can change in between. You’ll also need a way to recognize a repeat request from someone who already got a seat. These are questions to guide your choice. The store in Chapter 34 didn’t actually reserve seats, set aside stock, or process payments.

### Start with what Hermet can share

Choosing D1 still leaves a question. Should the same function read both the catalog and Tanaka’s shelf? After choosing the connection and name in `cloudflare.rs`, go to `src/manifest.rs` and decide what to make available when building shared pages or files.

| What we read | What to find in the pinned examples | How to decide who can see it |
| --- | --- | --- |
| Expected arrivals for everyone | Chapter 23’s `.shared_d1(crate::bindings::DB)` | Register a D1 database for reads from `Shared`. SQL picks the columns and rows. |
| Pickup instructions | Chapter 23’s `.shared_kv(crate::bindings::NOTICES)` | Register the namespace the page reads. Leave out `FEED`, where reports arrive before we check them. |
| Covers we can give everyone | Chapter 22’s `.shared_r2(crate::bindings::COVERS, "shared/")` | Register a bucket and key prefix together for public files. |
| My own stars | Chapter 27’s `/shelf` and `.only_for([MEMBER])` | Limit who can open the page. Read the stars in a Server Island and narrow them down by member ID. |
| A CSV of my shelf | Chapter 28’s `Download::private` and `.only_for([MEMBER])` | Check the member on every download and select the rows to give that person. |

You pass an entire database to `.shared_d1`. Hermet can’t automatically tell that a particular column is for members only. Check both what the Renderer building the shared HTML can access and which columns the SQL actually selects. Keeping just the shared data in a separate store can limit how much member information a mistaken query could reach.

Handle work that depends on the session on the Gate side, dividing it among Server Islands, forms, APIs, and other parts as needed. Even with `.only_for` restricting access to members, Tanaka and Suzuki are both members. To choose the rows, you need the individual ID verified through the session. This version of Hermet won’t let you register the KV namespace used for sessions with `.shared_kv` as well.

For the cover in Figure I-1, we chose a key beginning with `shared/`. If you keep members-only attachments in the same bucket, put them outside that prefix. The `.shared_r2` setting applies at Hermet’s entry point for public files. Check all the other ways to read from the bucket, too. Other delivery paths may have their own access rules.

### Tell similar jobs apart

| What you’re weighing | Question to ask | What Hidamari Books chose |
|---|---|---|
| Cron Triggers and Queues | Does work start because a time has arrived or because there’s one more job to do? | The clock starts the morning arrivals check. We hand off print requests one at a time. |
| Queues and D1 | Do we want to redeliver work or look up completed job numbers tomorrow? | The queue handles delivery. D1 records printed and pending jobs. |
| Durable Objects and WebSocket | Do we want work to reach the same object or to send news to connected screens right away? | We call a counter by name. For a conversation, we gather people in a room and send messages to those connected. |
| Sending email and verifying identity | Is it enough to send a message, or do we need to know the person received it? | We send a code, check the deadline and attempt count, and compare the value that comes back. |
| Rate Limiting and keeping an exact count | Do we want to ease the load at the entrance or enforce the exact number of attempts remaining for a particular ID? | We reduce repeated requests at the entrance. We record the exact counts needed for identity checks separately. |
| Server caching and offline storage | Do we want less work for the server or a page we can read even without a connection? | We plan separately for a cache that serves the same notice and a dictionary you can read on the train. |

Cron Triggers use UTC. At 8 a.m. on Monday in Japan, it’s still 11 p.m. on Sunday in UTC, so convert the day along with the hour. In the day-of-week field of a cron expression, Cloudflare’s documentation numbers Sunday 1 and Saturday 7 (23-3). A schedule change may take time to reach every location.

And if we read arrival report 31 again, adding another 12 copies would give us the wrong count. Even work started by the clock needs a way to recognize a job we’ve already done.

Queues can also deliver the same item more than once. We could receive request 8 any number of times and still have just one row saying it was printed because D1 could skip an insertion with the same number. If the job involved sending email, a single row in our records wouldn’t prove that only one message went out.

### Look up combinations from the book

| What you want to build | Decide first | Smallest starting point | Add when needed |
|---|---|---|---|
| A small dictionary about books | The text for each entry and where to search | Prerendered HTML and a search within the list | A service worker to read without a connection. Consider a search index as the dictionary grows. |
| Favorites for each member | Where to check whose stars they are | A verified member and D1 rows connecting books to members | An entry point that checks the member and returns a CSV when someone wants to take their shelf along |
| A print desk for the reading group | What counts as one job | A queue for request numbers and a table of results | A second queue for jobs still unfinished after retries |
| A shared counter | Which people will change the same number | A Durable Object everyone calls by the same name | Decide how to maintain connections if you want to notify people besides the one who pressed the button right away. |
| A small bookstore | The dividing line between products everyone sees and quantities that vary by member | Shared product information and a cart that checks the member | R2 if you need to replace pictures independently of the site |

Do you need to look up a member’s name just to show a single cover? If anyone can see the picture, you can serve it through the same entry point for everyone. Who gets to see the names of the people who starred that book is a separate decision. Decide both where to keep the information and who may receive it.

### What a local result still leaves open

| What we could verify locally | What to check separately before going live |
|---|---|
| We could retrieve matching rows from D1. | The target database, permissions, timing with real row counts, and how to recover |
| We could replace a KV value. | When it becomes visible farther away and how long an old notice is acceptable |
| We could read a cover from R2. | Who can access the bucket and other delivery paths, how much it stores, and the volume of reads and writes |
| We could run scheduled jobs and retries. | Delivery intervals, how to spot duplicates and failures, and who will reprocess them |
| We could see the same number on two screens. | How to recover after a disconnect and how long people wait with the expected number of participants |
| A verification code appeared in our local mail. | Permitted sending domains and addresses, delivery to the recipient, and the plan in use |
| We saw the response when we reached a limit. | How to count requests from multiple locations. Keep an exact usage count separately from the limit at the entrance. |

When you estimate costs, take “How many people visit in a day?” one step further. Each time one visitor opens a list, how many images do you serve, how many rows do you read, and how many writes do you make? A failed delivery may need another attempt. Put your actual plan and the units each service counts on the same sheet as your estimates.

#### How many keys do you read in one visit?

When you work through usage as in Section 40-7, counting only the rows on the screen misses work that happens before we build the page. Suppose we’re using the pinned version of Hermet with sessions configured. A request arrives with a cookie in the expected format, and we reach the point of loading the session once. That involves three KV keys.

| What we check | Keys read |
| --- | --- |
| What’s in this session? | 1 |
| Has someone signed out of this session? | 1 |
| Is there a marker invalidating earlier sessions for this user? | 1 |

Even if we read all three in parallel, we still look up three keys. If we load a session under those conditions 100 times a day, allow for 100 × 3, or 300 key reads, just for this part. Without sessions or without a cookie in the expected format, we never get to those three reads. Multiplying every page view by three would throw off the estimate.

Next, add what visitors actually opened. In Figure I-1, the numbers depend on whether fetching the images also reads D1, how many pictures we retrieve from R2, and whether the browser can reuse images it already has. Count work that starts even when nobody visits, such as scheduled tasks, separately from the lines you multiply by visitor numbers.

We’ve estimated these counts by looking at where the program reads data. Check which operations are billable and how free allowances apply under the terms of each service and your plan.

### Where to read more

We chose the options in this appendix from the features we used in Hermet `4fbc67a`. Look up the names to use in your settings in Appendix H. We tested the store locally in the exercises. We didn’t sign up for a plan on a real account, deploy, send anything externally, incur charges, or measure performance around the world.

We checked each service against the official Cloudflare documentation linked from the first table on December 13, 2026. If you’re deciding where to store something, the [official guide to storage options](https://developers.cloudflare.com/workers/platform/storage-options/) is a good place to explore more choices. Prices and allowances change. Start at [Workers pricing](https://developers.cloudflare.com/workers/platform/pricing/) and follow the links to the current terms for the service you want.
