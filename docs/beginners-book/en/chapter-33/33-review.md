## Chapter 33 review — What we could open on a morning without a connection

All Aki opened at first was the manual’s table of contents. That makes the words we read for the first time after stopping the server a little special. “Take a bag from the blue shelf to keep the rain off.” That line was already on the computer before we even chose the article.

### Match what we did with what we checked

| What we did | What we learned from it |
|---|---|
| Read the build report | Three pages and the six files they need were selected |
| Waited for the save message on the contents page | There’s a Service Worker ready to work in this browser |
| Reloaded the contents and checked for a controller in the Console | The Service Worker took charge starting with the contents page we got after reloading |
| Stopped the server and opened the rainy-day article for the first time | Words we couldn’t read on the contents page had already arrived on our computer |
| Looked in “Cache storage” | A cache named with the `version` from the report held the pages, files, and a marker for a complete set |
| Read `白い棚` (“white shelf”) while connected | The server could return a page with the new contents |
| Stopped the server again after the version switch and read `白い棚` | The copy we use locally has the new words too |
| Searched for `伝票` (“packing slip”) and opened the delivery article | Both our first search and the other article we read next could use what we had locally |

When to stop the server and which page to open depended on what we wanted to check. We compared three places, the report on the store side, the display on the screen, and storage inside the browser. That’s how we can tell “We prepared it,” “It arrived,” and “We could use it” apart.

Our observations here are from stopping a local server on the same computer. We haven’t measured the time it takes when a phone loses signal or when a version changes at an actual deployment. Before deploying, check the following separately from our local experiment.

- You can register a Service Worker only on `https://` sites and at addresses like `127.0.0.1` and `localhost` that point to your own computer. A phone on the same LAN won’t save the manual if you open it over an `http://` address there. A deployed `workers.dev` address uses `https://`.
- According to Hermet’s documentation, in Safari on a Mac, just the first page you open after disconnecting can take several seconds (about five seconds when measured). It tries the store for the page first and it can take that long to learn it can’t connect. The documentation says the page opened immediately in Chrome on the same Mac and in Safari on an iPhone.
- The same documentation says a site with a custom domain and Cloudflare Web Analytics enabled hasn’t been checked yet. It also says features that rewrite files other than HTML along the way can keep a new version from coming together completely and prevent the switch.

### Check your understanding

1. After we stop the server, the contents page we were looking at is still on the screen. Can we say we’ll be able to read an article we’ve never opened offline too?
2. Someone coming to use the manual for the first time before the store opens arrives after the connection goes down. If we opened the manual yesterday on the next computer over, can they read it on their computer too?
3. The report for the new manual shows the same file count and byte count as before. Can we conclude we built the same thing?
4. We saw “white shelf” while connected. What should we check next to be able to say we’ll know the new location even if the connection goes down?
5. We’ve hidden links to an article in search results from people who shouldn’t read it. Have we protected text they shouldn’t have on their computers?
6. We decide to retire the manual, remove `.service_worker(…)` from `cloudflare.rs`, and deploy. What happens in the browsers of people who’ve opened the manual before?

### Answers and explanations

#### 1 Open it after stopping the server

The contents page still being on the screen doesn’t tell us enough. Make sure we can’t get anything from the server, then ask for an article we haven’t opened yet and read a sentence found only there. Use that page’s own URL, including the final slash, to open it.

#### 2 Who has a copy?

The copy is inside the browser we used yesterday. We’ll also need to open the manual in the browser that person uses while there’s a connection and check that it’s finished getting ready.

#### 3 A way to tell versions apart

No. The change from `青` (blue) to `白` (white) is an example. Compare the version markers in the build reports and actually read the part you changed. On the browser side the same marker appears in the cache name in “Cache storage.”

#### 4 The article that arrived and the set we have locally

Once the new version is complete and has taken over, stop the server and open the article again. You can also confirm the switch by checking that only the cache with the new name remains in “Cache storage.” To check the search text as well as the article body, search for both the old and the new shelf colors.

#### 5 Where the search text goes

Hiding just a link leaves the search text we’ve already handed over on the person’s computer. When choosing source materials for the manual, check which readers you can give them to.

#### 6 What to write when you retire it

The previous Service Worker and its cache will still be there. Change the setting to `ServiceWorker::removed()` and deploy with it in place. Then on that person’s next visit they’ll get a new `/sw.js` that just does cleanup, removing the previous registration and cache. Leave it deployed that way for as long as people with a previous version might return.

### Key terms

#### Where you read

| First seen | Term | Memory aid |
|---|---|---|
| 33-1 | Offline | Here, unable to connect to the other end |
| 33-1 | Online | Able to communicate |
| 33-1 | Service Worker | A program the browser runs for a site that can respond to requests to fetch pages and other resources |

#### Settings for the manual

| First seen | Term | Memory aid |
|---|---|---|
| 33-2 | Build::prerender() | Chooses the option to make pages ahead of time during the build |
| 33-2 | .service_worker() | A method to pass Service Worker settings to Hermet |
| 33-2 | Scope | Here, the range the Service Worker is responsible for |
| 33-2 | ServiceWorker::scope() | A function that uses a path to specify where the scope starts |
| 33-2 | --no-watch | Turns off watching for changes and rebuilding automatically |
| 33-2 | navigator.serviceWorker.controller | The Service Worker in charge of the open page, or null if there’s none |
| 33-4 | ServiceWorker::removed() | A setting that has the old Service Worker and cache cleaned up when you retire the Service Worker |

#### Characters and CSS

| First seen | Term | Memory aid |
|---|---|---|
| 33-3 | Font | A set of character shapes |
| 33-3 | font-family | The CSS property that lists fonts to display text in order of preference |
| 33-3 | @font-face | A CSS rule connecting a font name to details such as where to load it from |
| 33-3 | src for a font | Specifies where CSS should load the font from |
| 33-3 | url() in CSS | Gives the location of a file |
| 33-3 | format() in CSS | Here, tells the browser what format the font is in |
| 33-3 | css | A Hermet setting for where to put page CSS |
| 33-3 | font_css | A Hermet setting for where to put the @font-face part |
| 33-3 | Cache storage | Where to look in the developer tools to see what Service Workers and the like have saved in the browser |

#### Getting ready to search

| First seen | Term | Memory aid |
|---|---|---|
| 33-5 | Search index | A collection of information you can look up to find which text is where |
| 33-5 | join in Rust | A method that joins multiple strings with a specified string as the separator |
| 33-5 | export in JavaScript | Makes a name available outside a module for other code to use |
| 33-5 | hermet::built_modules | A function that names JavaScript files made at build time and registers them for pages to use |
| 33-5 | null in JavaScript | A value that indicates the absence of a value |
| 33-5 | import() in JavaScript | Loads a module by name when you need it |
| 33-5 | Destructuring assignment | Here, taking a property by name in JavaScript and putting its value into a variable of the same name |

### On to the next chapter

With the manual we could hand over the articles, the pictures, and even the search text the day before. For both articles, for the whole booklet, we could answer yes to the question about sharing we asked in Chapter 1, “Is this information the same for everyone?” We thought about what we could safely hand over all the way down to choosing the text to search.

Next chapter we’ll build Hidamari Books itself. Some things on a product page can stay the same no matter how many people we give it to. There’s the book title, the cover, and the price. But near the top of that very same page we’ll also find things that depend on who opened it, like a greeting by name and the number of books in the cart. There’s also the quantity someone is in the middle of choosing in an input field.

We won’t necessarily get a single answer for the whole thing the way we did for the manual. Sharing, personalization, and what we can do in the browser. Where on a single page will the answers to our three questions start to differ?

Next up — Chapter 34 — Building a small online store
