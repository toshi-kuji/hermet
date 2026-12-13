## Chapter 10 review — What a stopped clock taught us

In this chapter we opened the same `/clock` dozens of times. Right from the beginning, the words on the clock were “Page created at.” They didn’t say when the person opening it now arrived. When did that line change, and when did it stay the same? Let’s put our notes back in order and read the numbers again along with their label.

### Three choices for the same page

The line of Rust we wrote to read the time stayed the same all the way through this chapter. What changed was the end of the `/clock` line in the manifest.

The far right of the table shows our records from sending requests to the same place in succession with `hermet dev`. We’ve put the value of `x-hermet-renderer-cache-control` first, then the value of `x-hermet-renderer-cache`, which tells us whether we used a copy for that request.

| What the bookstore wants | Setting we used locally | When we open it again | Key header values |
|---|---|---|---|
| Make it every time | `.cache(Cache::None)` | Read the clock again | `no-cache`, no result line |
| The same copy is fine within a minute | `.cache(Cache::Ttl(60))` | If there’s a usable copy, we see its time | `public, max-age=60`, `MISS` → `HIT` |
| The same content is fine until we publish again | `.until_deploy()` | If there’s a usable copy for the same version, we see its time | `public, max-age=31536000`, `MISS` → `HIT` |

Remember, the values on the right are from our local records. Two things differ on a published site. First, even a page with `Cache::None` gets a result line, and you may see words such as `EXPIRED` when it’s remade. Second, on deployment all three rows start with an empty shelf. Even if time remains on a `Cache::Ttl` setting, the new version doesn’t use a copy from the previous version. Where the three differ is in what else besides deployment tells us it’s time to make the page again.

Which of these three options has the browser save the page it receives to use on the next visit? In fact, in every row we tell the browser `Cache-Control: private, no-store`. The column at the far right tells us what happened inside the bookstore. What the browser pulled from a local copy in this chapter was the JS file beginning with `counter.`. It went back for the page HTML. Remember the row with `(memory cache)` in the “Size” column?

If the clock stops, where do we start looking? First check whether you were watching the same tab left open or sent another request. Next open “Response headers” for that request and read the names from the far left.

- To see whether the browser can keep what it received, read `Cache-Control`.
- To see what instructions went out inside the bookstore, read `x-hermet-renderer-cache-control`.
- For a clue to whether that request actually used a copy, read `x-hermet-renderer-cache`.

That last line didn’t always come with the response. Keep separate notes of what you actually found on your computer and what you predicted from reading the settings.

### Check your understanding

1. In one entry for `/clock` you found both `Cache-Control: private, no-store` and `x-hermet-renderer-cache: HIT`. Did the browser break the rules?
2. You received `200 OK` and `MISS` together. Was the clock file missing?
3. A page good for ten seconds was first prepared at noon. You ask for the same page at the same location six seconds later and 12 seconds later. Assuming the copy stays until it expires, what hour, minutes, and seconds will you see each time? Ignore the time it takes to read the clock and send data.
4. You leave the clock page open and untouched for 20 seconds. The TTL is ten seconds. Did the numbers on the screen change twice?
5. To let the bookstore staff quickly correct a book’s release date if it changes, you’ve made the page read the date from a database. Is it fine to keep using `.until_deploy()` as before?
6. You’ve edited the template for a page with `.cache(Cache::Ttl(3600))` and deployed it. Will a copy made ten minutes before deployment keep showing up for another 50 minutes?

### Answers and explanations

#### 1. At the other end of the trip to the bookstore

The browser can be following the rules here. A `HIT` can happen even with no copy at all on this person’s computer. Where the browser sent its request, there was a copy still good to use in front of the Renderer.

For example, picture opening a clock page good for one minute and having a friend open the same page for the first time three seconds later. It’s a first visit for your friend’s browser, but the bookstore is on its second visitor. It’s no surprise if the time you saw appears on your friend’s screen.

#### 2. Which copy was missing?

You got the page. The `200 OK` shows we could fulfill the request for the clock page. The `MISS` records that we didn’t find a usable copy when we looked along the way.

Think back to the `load` we wrote to see what happened then. We can read the clock there and make a page with the reading in it. That’s how the first person got to see the time too.

#### 3. Do we get another ten seconds after six?

The display after six seconds is 12:00:00. After 12 seconds it’s 12:00:12. The page made at noon had a set lifetime of ten seconds. When we used it six seconds later, it had four seconds left.

If we’d read the clock again at that point, the screen after six seconds would have said 12:00:06. We actually used the same copy, so both its creation time and its expiration time stayed the same. It’s only when the visitor arrives after 12 seconds that we read the clock again.

#### 4. A screen left open

The numbers don’t change. We never built anything to deliver a fresh page to someone still watching the screen when the copy expires. The browser keeps displaying the text of the HTML it already received.

What if someone else visited during those 20 seconds and a fresh page was made? Your own screen would still stay the same. It’s like the time we compared two people’s screens and only the person who reloaded saw the new time.

#### 5. The day the release date changes

Would we publish the site again every time we corrected a book’s release date? If all the bookstore staff do is edit one spot in a database, the date we want to show changes while we’re still using the same version of the site. The assumption behind choosing `.until_deploy()` no longer holds.

Hermet also has a way to prevent that combination. When you set up a page to receive tools from Hermet to read a database while making the page, you can’t choose `.until_deploy()` for it. If you want the very next person after the edit to read the new date, making the page every time is one option. If the old date is fine for a little while, decide how long you can wait and choose a TTL.

#### 6. Even with seconds left

The old copy won’t keep showing up. On deployment, pages with `Cache::Ttl` also start with an empty shelf. The cache key we use to find a copy includes the site version. When a request reaches the new version, we make the first page with the edited template.

If you remember `.until_deploy()` as the only setting that means “remake on deployment,” this is where it gets confusing. The difference is whether there’s another cutoff besides deployment. With `Cache::Ttl(3600)`, even without a deployment we’ll make the page again on a request after an hour. With `.until_deploy()`, we can keep using the copy until deployment.

### Key terms

| First seen | Term | What to remember |
|---|---|---|
| 10-2 | `worker::Date::now()` | A call that reads the current date and time where the program runs |
| 10-2 | `.cache(Cache::None)` | Have the Renderer make the page on each request without simply reusing a saved copy |
| 10-2 | UTC | Coordinated Universal Time, a reference computers use to set their clocks. Nine hours behind clocks in Japan. |
| 10-3 | Browser cache | How a browser stores copies of responses locally and reuses them |
| 10-3 | Response header | An item accompanying a response body that gives information such as how to handle it |
| 10-3 | `Cache-Control` | The header that tells us whether we can store something in a cache and how we can use it |
| 10-3 | `private` | Disallows storage in a cache shared by multiple people |
| 10-3 | `no-store` | Disallows storage in a cache for use on later requests |
| 10-3 | `x-hermet-renderer-cache-control` | A record for checking the storage instructions the Renderer gave |
| 10-3 | `no-cache` | Requires a check every time before reusing a stored copy. Storage itself is allowed. |
| 10-3 | `immutable` | The contents won’t change, so there’s no need to check before expiration |
| 10-3 | `(memory cache)` | A sign in the “Size” column that the browser used a local copy |
| 10-4 | Edge cache | A cache at a Cloudflare location near the reader that can use the same copy for multiple people |
| 10-4 | TTL | How long we can treat a cached copy as fresh and use it |
| 10-4 | `public` | Allows storage in a cache shared by multiple people |
| 10-4 | `max-age` | Specifies how many seconds we can consider something fresh |
| 10-6 | `x-hermet-renderer-cache` | A header where Hermet copies the result of the cache lookup in front of the Renderer (`cf-cache-status`) |
| 10-6 | `MISS` | A record that there was no usable copy and the request went further back to get one |
| 10-6 | `HIT` | A record that there was a usable copy and the cache returned it |
| 10-6 | `EXPIRED` | A record you may see on a published site when a fresh page was made in place of an expired copy |
| 10-7 | Expiration time | The point when the period for using a saved copy as it is ends |
| 10-8 | Cache key | An identifier for finding the right copy. Includes the site version too. |

### On to the next chapter

You have `bookshop/clock` on your computer, `/clock` is set to `.until_deploy()`, and the local server is stopped. If someone wants to know when the page was made, you can show them this clock.

When we show Aki the clock on the screen, there’s a thoughtful pause. “We can leave the time the page was made just as it is. But could we add just one more line underneath, for the person who’s here now, with the time they arrived?”

What Aki wanted to know was when a customer arrived. We’d like to hold on to one copy and still give out a fresh time with every visit. Keep the time we made it as it is and write in just the arrival time when we hand it over. Let’s try that with a notice from Hidamari Books.

Next up — Chapter 11 — Making one part of a page dynamic
