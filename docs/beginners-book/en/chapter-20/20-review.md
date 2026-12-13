## Chapter 20 review — What time does the reading group start?

“I just checked the bookstore’s bulletin board, and it still says 2 p.m.”

When the call came, Aki asked, “Could you try reopening the page?” The customer had already tried twice. Which page were they looking at? “The page with today’s news.” Aki had just checked the bulletin board, `/board`. The customer had `/today` open.

“Thank you. The reading group starts at 3 p.m. So the old time was still showing in today’s news too.”

What the customer needed right away was an answer that would tell them when to leave home. Once Aki had given them that, the last save came to mind. Clicking Save had led to `/wait` instead of the editor, with the message “We haven’t confirmed the update on the board yet.” Aki had clicked “Check the saved notice,” read 3 p.m., and opened `/board` too, just to be sure. It said 3 p.m. That seemed to take care of everything.

The copy of `/board` had probably happened to expire a little earlier. Opening the page rebuilt it with 3 p.m. The copy of `/today` still had time left. On a day when the purge doesn’t go through right away, the copies refresh one by one as they reach their own expiration times. That’s the same gap we traced using the minutes after 10 a.m. in 20-2. Aki reopened `/today` too and confirmed that it still said 2 p.m. In less than a minute that page changed to 3 p.m. as well.

### One notice, different places to check

| What we want to know | What we looked at in the local bookstore |
|---|---|
| What time we saved | The result of reading row 1 of `notices` again |
| Where we received the old message | The path of the page and the body that arrived when we reopened it |
| Whether we used a copy | `x-hermet-renderer-cache` for that request |
| Which copies we targeted for a purge | `Purge::Page` or `Purge::Tag` after the write |
| What happened to that request | The return value of `deps.purge` |
| Whether the customer got the update too | The message they could read when they requested the page again |

We put the very same message on `/board` and `/today`. When you decide which row of a table to use, it’s a good idea to jot down which pages you’d like to rebuild the next time that row changes. Our `notice` tag let us leave that reminder right in the program.

### Check your understanding

1. You change the notice to 3 p.m. and the board still says 2 p.m. even after a reload. Which two records do you check before deciding the save failed?
2. If you remove a copy before updating the table, what could a customer visiting in between set in motion?
3. You requested `Purge::Page` for `/board` alone. Why does `/today` show the old time even though it uses the same `notice::read`?
4. For the sign by the register, you put the same notice on a third page that reuses a copy for 60 seconds. Your purge request line already uses `Purge::Tag`. What do you check on the new page?
5. The result of the purge after saving was `Ok(PurgeOutcome::Skipped)`. Should you tell the editor the save failed? Which page do you send them to?
6. When you reopened both local pages right after saving, you could read the new time. Can you say someone far away with the page already open can also read the new time right after you save?
7. At a bookstore that keeps its book information in D1, you add book 3 to the table. You open `/books/3` right afterward and get a 404. The table definitely has row 3. What could have happened?

### Answers and explanations

1. Look at the result of reading row 1 of the table directly and the response you got when you reopened the board. If D1 says 3 p.m., the body you received says 2 p.m., and there’s a `HIT`, you know the message came from a copy made earlier. Check before saving the same message again.
2. Without a copy, the site might read the table while it still says 2 p.m. and make another copy with 2 p.m. Even if you change the value in D1 alone to 3 p.m. immediately afterward, the copy you just made stays in place.
3. You specified a page path. Even though we make the pages the same way, `/today` falls outside that specification and its copy is still usable.
4. Give the new copy the `notice` tag too. First check for a `HIT` with a copy you made with the tag. Then change the notice and reopen all three pages before the copies expire to check that the new message arrives.
5. The table update has already succeeded. `Skipped` means we didn’t run the purge in an environment without a purge mechanism (`wrangler dev` in this version). Send the editor to `/wait` and give them a way to read the saved message again on `/edit`.
6. No. The open page is one we’ve already handed to that person. Even for the response they’d get on reopening it, our local experiment alone can’t measure when things will change for someone far away. In production, it also takes time for a purge request to reach the different locations.
7. Someone may have opened `/books/3` shortly before you added the row. The “not found” response from that visit can stick around as a cached copy, for 60 seconds by default. After adding the book, purge `/books/3` with `Purge::Page` or specify a tag like `book:3` to purge, and you can build a fresh page starting with the next visit.

### Key terms

| First seen | Term | Memory aid |
|---|---|---|
| 20-1 | `Shared::first` | Method that reads the first matching row, if any, from a database we can share into the type we specify |
| 20-3 | Purge | Removing specified copies from a cache |
| 20-3 | `Deps::purge` | Method that requests a purge of the Renderer cache |
| 20-3 | `Purge` | Type that specifies which copies to remove |
| 20-3 | `PurgeOutcome` | Type that tells us what happened to a purge request |
| 20-4 | `Purge::Page` | Targets the page at a specified path for a purge |
| 20-4 | `PurgeOutcome::Done` | Here, a value saying the purge request was accepted. In production it doesn’t confirm arrival at every location |
| 20-4 | Wildcard | Matches any value without giving it a name |
| 20-5 | Cache tag | Name attached to copies so we can handle ones with the same mark together |
| 20-5 | `.tags()` | Method that registers how to choose cache tags for copies of a page |
| 20-5 | Closure | Function you can write in place that can use values from its surroundings |
| 20-5 | `Purge::Tag` | Targets all copies with the specified cache tag for a purge together |
| 20-5 | `.not_found_ttl()` | Method that sets how many seconds to keep a copy of a “not found” response (404). Defaults to 60 seconds |
| 20-6 | `RateLimited` | Value telling us a rate limit caused a purge request to be turned down |
| 20-6 | `Skipped` | Value telling us nothing was done in an environment with no purge mechanism (`wrangler dev` in this version) |
| 20-6 | `Queued` | Value telling us a purge that couldn’t run immediately was accepted as a job for later |

### On to the next chapter

Our table this time had just one notice, number 1. Looking at it reminded Aki of the card on top of the shelf that gets replaced every week. Maybe we could put the words on that card on the website too.

“All I need is to be able to ask for ‘This week’s feature’ and get that one line back.”

We already know how to assign a number and set up a table. Is there a way to give a storage spot a name, ask for it by name, and get back a single card with whatever’s written there?

Next up — Chapter 21 — Storing small pieces of data in KV
