## Chapter 33 review — What we could open on a morning without a connection

At first, Aki only opened the manual’s table of contents. Being able to open an unread article after stopping the server and read “Take a bag from the blue shelf to keep the rain off” worked because the Service Worker had already precached the pages and search index during that initial visit.

### Mapping verification steps to observed behavior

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

Comparing three places—the build report (server side), on-screen status (UI side), and Cache Storage (browser storage)—separated “built,” “delivered,” and “usable offline.”

Because this chapter simulated offline mode by stopping a local server, mobile signal drops and real deployment switch times were not measured. Before deploying to production, verify the following caveats separately:

- **HTTPS requirement**: Service Workers register only on `https://` sites, `127.0.0.1`, and `localhost`. Opening the local server over `http://` from a phone on the same LAN will not save the manual (`workers.dev` deployments use `https://`).
- **Initial offline delay in macOS Safari**: According to Hermet’s documentation, on macOS Safari the very first page opened after disconnecting can take several seconds (about 5 seconds in measurements) while Network-First determines the server is unreachable. Chrome on the same Mac and Safari on iPhone opened immediately.
- **Interference from asset-rewriting features**: The same documentation notes that custom domains with Cloudflare Web Analytics enabled have not been verified, and that features rewriting non-HTML files in transit can prevent a new version from completing and activating.

### Check your understanding

1. After we stop the server, the contents page we were looking at is still on the screen. Can we say we’ll be able to read an article we’ve never opened offline too?
2. Someone coming to use the manual for the first time before the store opens arrives after the connection goes down. If we opened the manual yesterday on the next computer over, can they read it on their computer too?
3. The report for the new manual shows the same file count and byte count as before. Can we conclude we built the same thing?
4. We saw “white shelf” while connected. What should we check next to be able to say we’ll know the new location even if the connection goes down?
5. We’ve hidden links to an article in search results from people who shouldn’t read it. Have we protected text they shouldn’t have on their computers?
6. We decide to retire the manual, remove `.service_worker(…)` from `cloudflare.rs`, and deploy. What happens in the browsers of people who’ve opened the manual before?

### Answers and explanations

#### 1 Open it after stopping the server

Seeing the already-loaded table of contents is not sufficient. After stopping the server, navigate to an unread article’s exact URL (including the trailing slash) and verify that text unique to that article renders.

#### 2 Who has a copy?

No. The cache lives strictly inside the browser used yesterday. That person’s browser must also open the manual once while online and complete caching before going offline.

#### 3 A way to tell versions apart

No. As seen when changing `青` (blue) to `白` (white), content can change while byte counts remain identical. Compare the `version` hash in the build report (and the matching Cache Storage name in the browser) and verify the updated text directly.

#### 4 The article that arrived and the set we have locally

After activating the new Service Worker, stop the server and reopen the article. Confirm activation by checking that only the new cache remains in Cache Storage, and test both old and new terms (`白い棚` and `青い棚`) to verify the search index updated as well.

#### 5 Where the search text goes

No. Hiding links in the UI does not remove the article text from the search index already downloaded to the client. Filter out non-public content when selecting source files for the build.

#### 6 What to write when you retire it

The old Service Worker and its cache remain in existing visitors’ browsers. Instead of deleting the setting, deploy with `ServiceWorker::removed()` so returning browsers receive a cleanup `/sw.js` that unregisters itself and deletes Hermet’s caches. Keep this deployed while users with older versions may return.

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

Because the Chapter 33 manual consisted entirely of public information shared by all users, pages, assets, and the search index could be precached as a single unit.

In Chapter 34, we build the Hidamari Books mini e-commerce site itself. A product page mixes shared book data (title, cover, price) with per-user data (logged-in member name, cart count) and client-side UI state (selected quantity). We design and implement the boundaries between shared data, per-user data, and browser state within a single page.

Next up — Chapter 34 — Building a small online store
