## Chapter 21 review — Replacing a single line

It’s Monday morning and you’ve come to put up this week’s sheet at the store entrance. Out comes last week’s card and in goes this week’s. That changes the line the next visitor reads.

At our local bookstore that quick motion came down to one `put` command. Looking back, we had quite a few places to check between replacing the words on the card and getting them in front of customers.

### From writing to reading

We gave the bookstore namespace the binding name `NOTICES` and named one item inside it `banner`. Just changing the case of a letter in the key left us unable to find a line that should have been right in front of us. To specify the item we want, we need to get both the place and the key right.

To put the value we checked with `get` on the page, we registered a place pages could read with `.shared_kv(NOTICES)`. That registration applies to the whole `App` and makes an entire namespace readable. When we make `/notice`, we read `banner` inside that namespace with `kv_text`. We had a line to put in the strip on screen even on a day when the key had expired and disappeared. On the other hand, when we couldn’t perform the read itself, we gave the page a `500` and kept no cached copy.

With that in place, switching from travel writing to short story collections takes no change to the program. In the `bookshop/banner` project on your computer now, we’ve set the page back to `Cache::None`, put in the short story collections notice with no expiration time on the value, and stopped the server. The value survives a stop because KV stores it at the location we saw on the `Storage:` line.

If you lose track locally, check the keys with `list` and the value with `get` in the terminal. When you compare the message in the strip on `/notice`, check that the browser has sent a new request too. Even when `get` couldn’t find the expired `banner`, `/notice` said “There are no notices right now.” Wanting a value gone for the day is one thing. Closing the store is another.

### Answering “Will it change right away?”

At one point Aki read travel writing with `get` while a customer read short story collections in the browser. We had a usable copy of the page, so we hadn’t gone to fetch the new line yet. Locally, the clue was a `HIT` in `x-hermet-renderer-cache`.

For the same question on Cloudflare, we’d add that even when we rebuild a page, we may read the previous notice in some places. With KV, even “save, then purge,” the order we learned in Chapter 20, couldn’t guarantee the new message would show up on its own. So Hidamari Books made sure customers could pick up the books whichever notice they saw around the changeover.

This time we left the writing to local commands. At a deployed bookstore we could change notices by writing from a form handler or from a job that runs at a set time. We’ll cover the second approach in Chapter 23.

### Check your understanding

1. In `hermet dev kv NOTICES get banner`, what do you change to read a different key? What do you change to put a new message under the same key?
2. You put up the bookmark notice with `--ttl 60`. A little over a minute later, a local `get` gives you `Failed: no such key`. Should `/notice` give you a 404 too?
3. You see travel writing with `get` in the editing window and short story collections in the browser. The page the browser received is marked `HIT`. Can you tell from this result that KV returned an old value while we made the page?
4. Aki used to say, “All I need is this week’s notice.” Now it’s “I’d like people to be able to read all of last month’s notices in date order.” Where would you start changing our approach?
5. Aki’s also interested in keeping track of available seats for the reading group in KV. What would concern you if two people saw the same last seat?
6. When you open `/notice`, neither the strip nor the store name appears. You get a page that just says “Something went wrong.” `hermet check --full` passed. Where do you look before putting the notice back in KV?

### Answers and explanations

1. To read another item in the same namespace, replace `banner` at the end with its key. To change the contents of `banner`, change `get` to `put` and put the new message after `banner`. If you want to read the old notice again later, decide how to keep it before replacing it.
2. The page stays even after the notice expires. In our finished local version we get HTML that says “There are no notices right now.” with a 200. If the read itself fails, we can’t conclude there’s no notice. In that case we get a 500 instead of a 404 or a 200.
3. No. We answered that request with an existing copy of the page. That `HIT` tells us nothing about the result of another read from KV.
4. Start by keeping the previous notices when you write. For example, add one row per notice with the date and text to a D1 table, and you can select last month’s rows and sort them by date. KV’s `list` was a local command. We had no way to get a list from the page.
5. Both people can read the same `1` before anyone changes it. We can’t promise both a seat on the strength of a read. Separate from where we show the notice, we need a way to reserve a seat while checking availability and to check the result before answering.
6. Look in the server window. If you see `load /notice: Shared: NOTICES is not a shared-data KV declared with App::shared_kv`, `.shared_kv(NOTICES)` is missing from `src/manifest.rs`. We couldn’t get to the read, so we get a `500` whatever value is in there. A passing check doesn’t prove we have this registration.

### Key terms

| First seen | Term | Memory aid |
|---|---|---|
| 21-1 | Banner | Strip across a page to draw attention to an announcement |
| 21-1 | Workers KV | Cloudflare service for storing a value under a key and retrieving it with that same key |
| 21-2 | KV namespace | Place to keep a collection of KV key-value pairs |
| 21-2 | `Kv` | Type for a name that connects to KV in our configuration |
| 21-3 | `hermet dev kv` | Command for working with the KV of a site running locally |
| 21-3 | `put` (KV) | Save a value under the specified key |
| 21-3 | `get` (KV) | Read the value under the specified key |
| 21-3 | `list` (KV) | List the keys in the specified namespace. Used in a local command |
| 21-3 | `delete` (KV) | Remove the specified key and its value |
| 21-4 | `kv_text` | Method on `Shared` to read an item in the specified KV as a string |
| 21-4 | `.shared_kv` | Registers a KV that `Shared` may read for the whole `App` |
| 21-5 | `--ttl` | Here, an option specifying the lifetime in seconds of a value written to KV. At least 60 seconds |
| 21-6 | Eventual consistency | Reads in different places can disagree right after a change but eventually agree if there are no further updates |

### On to the next chapter

We could retrieve this week’s line just by giving the name `banner`. But short messages are only part of what comes into a bookstore. With every new book comes a picture of its cover too. Some customers may have forgotten a title but still remember the color of a cover they saw on the shelf by the window.

Could we store a picture much larger than one line of text under a name and retrieve it by that name too? And who will replace that picture, and when?

Next up — Chapter 22 — Storing files in R2
