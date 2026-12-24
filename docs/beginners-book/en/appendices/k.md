## Appendix K — Builder, Gate, Shared Renderer, and Patcher

Tanaka’s screen says “Cart (2).” Suzuki’s says “Cart (5).” They both read the same title and price. Did they receive the same page?

It depends on where you make the comparison. The shared HTML containing the title and price can come from the same cache. By the time the cart counts arrive, the contents differ. And to see how it all came together on the screen, you’ll need to look in yet another place.

### Look up the four names

The **Builder** checks the site and prepares what it needs to run before you publish it or run it locally. The **Patcher** puts the contents of components that arrive later into their places in the browser. We first met the names Gate and Shared Renderer in Section 4-2 and Patcher in Section 13-6.

| Name | When and where | What to look for in this book |
| --- | --- | --- |
| Builder | At build time, on a computer such as your development machine | `hermet build`, diagnostics during the build, the finished files |
| Gate | Each time a request reaches the Worker | Login, `only_for`, forms, personal files, Server Islands |
| Shared Renderer | In the Worker, for example when making a fresh copy of a shared page | The page’s `load`, shared HTML, the cache in front of the Shared Renderer |
| Patcher | In the browser, when it’s finished reading a component that arrived later. Hermet puts this small piece of JavaScript in the page’s `<head>`. | New content appears at a spot marked with `data-island`. |

The four names help us divide up the work. You don’t need to rent four servers. The Gate and the Shared Renderer are two ways of calling into the same Worker. There’s no URL a browser can use to call just the Shared Renderer directly.

### What we make at build time and what we make for each request

```text
Before the site runs    Builder
                          ├─ Program for the Worker
                          └─ Files ready to serve as they are

Once it’s running       Where a request goes
                          ├─ Ready to serve   →  Reply from static assets
                          └─ Worker handles it →  Gate receives the request
```

Figure K-1  Preparing the site and responding to a visitor

When you run `hermet build`, the build checks things like HTML placeholders, CSS, and settings and prepares the program and files the site will use. This is also when it extracts the JavaScript you wrote in Client Islands and turns selected pages into HTML ahead of time.

When we prepare the HTML for the business hours page in advance, we can’t fill in the number of books in the cart of someone who hasn’t visited yet. How much do we already know at build time? That’s the first distinction to make.

When a prepared file is served directly from static assets, the request skips the Gate. For a file whose readers we need to check one by one, keep it out of the folder of files anyone can receive. Give it an entry point that checks who’s asking. That’s one reason we served the shelf CSV through `Api::get` with `only_for([MEMBER], …)`.

#### Which way does a file travel?

When a page contains a link, there’s one request for the page with the link and another for what you get when you follow it. Think of downloading your favorites as a CSV. Whether you may open the member’s page and whether you may receive a file you found there are two separate decisions.

| What you want | Where it’s prepared | What to look for when a request arrives |
|---|---|---|
| Business hours anyone can read | The Builder generates the HTML in advance. | Static assets can answer directly. |
| A book description that may change but is the same for everyone | The Shared Renderer makes it and it’s cached as specified. | The Gate is the way into the page. A usable cached copy saves us from rebuilding the description’s HTML. |
| A CSV of the current member’s own shelf | The Gate checks the session and picks that member’s rows to make the file. | Look for the entry point registered with `Api::get(only_for([MEMBER], …), …)`. No need to go through the steps for building a shared page. |

All three show up as requests in the browser’s `Network` panel. Their URLs start at the same bookstore, yet they take different routes. Clearing the shared HTML cache in hopes of fixing the contents of a CSV, for example, won’t change how we select the member’s rows. Look up the path in `src/manifest.rs` first to decide which route to investigate.

### The Gate receives a page request

```text
The browser requests a page
                    ↓
                   Gate
                    ├─ Get the shared HTML
                    │    ├─ HIT   → Use the cached copy
                    │    └─ MISS  → The Shared Renderer makes it
                    │
                    └─ Prepare components for this visitor
                         For example, a Server Island reads the cart count
```

Figure K-2  Even with shared HTML ready, there’s work to do for the current visitor

A request that reaches the Gate can include cookies and a query string. They can give us a lead on a session or tell us which sort order someone wants. If we’ve restricted who can open a page, we check the required session before fetching the shared HTML.

The Gate builds a fresh page request for the Shared Renderer from the path. It leaves out the browser’s cookies, query string, and original request headers. That’s why the clock in Chapter 10 stayed at the same time even when we checked “Disable cache” in DevTools. The browser’s request to skip cached copies never made it into the request to the Shared Renderer.

If we’ve specified separate shared HTML for different kinds of members, the Gate distinguishes the copy for each group. That still doesn’t give us permission to put Tanaka’s individual records on a page shared with all members of the same kind.

A valid cached copy of the shared HTML in front of the Shared Renderer gives us a `HIT`. The Shared Renderer’s code for making the shared HTML doesn’t run that time. If there’s no usable copy and we get a `MISS`, the Shared Renderer prepares the page. These values come from Cloudflare’s cache status, which the Gate copies into `x-hermet-shared-renderer-cache` on the response. With `hermet dev` on your computer, you’ll mostly see `HIT` and `MISS`. In production you can see other values such as `EXPIRED`. Don’t expect one of those first two values on every response.

Even pages that use `Cache::None` can have a cached copy. That setting asks the Shared Renderer to check the copy again each time before it’s used. For pages with a number of seconds set by `Cache::Ttl` and for pages using `.until_deploy()`, the cache starts empty on deployment. The only exception is a `Cache::Ttl` page with `.keep_across_deploys(version)`.

Meanwhile, the Server Island that looks up the cart count runs at the Gate. Even a `HIT` for the shared HTML containing the title and price leaves that job to do. How much can we share, and what do we make for each request? That’s the second distinction.

### What starts first and what arrives first

On a page that uses both shared HTML and a Server Island, does one job have to wait for the other to finish? If we always had to wait for the Shared Renderer to finish before starting on the component, we could spend quite a while waiting to look up a member’s cart even after we’d checked who they were.

In the version we use in this book, the order in which work can start depends on whether choosing the page requires a session.

| Condition on the page | What goes first | When the Server Island can start |
|---|---|---|
| `.only_for` restricts access to members. | Read the session and decide whether to let this person in. | Once we know they can come in, as we start fetching the shared HTML |
| Each membership category has its own shared HTML. | Read the session to decide which category to serve. | As we start fetching the shared HTML for that category |
| We don’t use a session to choose the page. | Fetch the shared HTML and read the session concurrently. | When we finish reading the session |

For example, when we added a greeting to the members-only reading group notice, the first decision was whether a regular member could come in. For someone who got through, `who` could prepare their display name while we fetched the shared HTML containing the time. If we send someone to log in because they can’t open the page, we never get as far as preparing their greeting.

Even if a component finishes first, we won’t send it to the browser on its own. When the page gets a 200, we send the shared HTML first, followed by the contents of the components that are ready. If the shared page comes back with a 404 or another error, we don’t follow it with components intended for that page.

```text
Read one response in the order the parts arrive

First       Shared HTML
              Product name, price, place for the cart count
                      ↓
Later       Component prepared for this request
              On Tanaka’s visit    Cart (2)
              On Suzuki’s visit    Cart (5)
                      ↓
            End of the document
```

Figure K-3  Two visitors with different counts can use the same shared part

There’s no point in the diagram where the browser makes another GET for the count. The contents of the component arrive farther along in the same response. If you’re tracing a page that calls a separate API when someone clicks a button, trace that request separately.

#### What if the bottom of the page is ready before the top?

Suppose a product page shows the cart count at the top and the member’s shelf at the bottom. Both are Server Islands. If we find out the count while we’re waiting for D1 to list the books, we’d like to send the count first. What if the shelf is ready while we’re still waiting for the count?

In this version, once we’ve sent the shared HTML, we send the contents of the components in the order the work finishes. It’s fine for the shelf at the bottom to arrive first and the cart count at the top to arrive second. We have a way to tell what goes where without guessing from the order of arrival.

### How does the Patcher find the right spot?

The HTML that arrives first marks a spot with `data-island`. Later the contents for that spot arrive inside a **`<hermet-patch>`**, an element Hermet adds to tell us which Server Island this piece belongs to.

The **`for`** attribute on that wrapper gives the name of the matching `data-island`. An element called **`<hermet-end>`** signals that we’ve read the wrapper all the way to the end. You don’t need to write either element in a bookstore template yourself.

```text
Spot already there     data-island="articles"
                                ↑  Look for the same name
Wrapper arriving later hermet-patch with for="articles"
                                │
Contents               List for the requested sort order and page number
```

Figure K-4  Where to put the list that arrives later in Work Notes in Chapter 35

Once the wrapper is complete, the Patcher replaces what was inside the destination with the new contents. It removes the spent wrapper from the DOM. That’s why a marker you can see when you read the document you received in DevTools may have disappeared by the time you look in the finished page’s DOM.

### Keep a shared list in Work Notes from Chapter 35

We tried this locally in `notes`, the Work Notes site at Hidamari Books. We opened a tag page first at `/tags/cache`, then at `/tags/cache?sort=oldest&page=2`. The second query string asks for page 2, oldest first. Both paths are `/tags/cache`.

To see how the page works, find `data-island="articles"` in `src/pages/tag.html`. Alongside the name marking the spot to replace later, you’ll find `{listing}`. The interesting part here is what we put in that spot right from the start.

| File to read | What to look for | Its job on this page |
|---|---|---|
| `src/pages/tag.rs` | `load` and `View::DEFAULT` | Prepare the first page of articles for that tag, newest first, in the shared HTML’s `listing`. |
| The same `tag.rs` | `"articles"` and `with query("sort", "page")` | Pass the sort order and page number to the function that builds this component. |
| `src/components/tag_listing.rs` | `render` | Skip the replacement for the default view. If someone asks for a different view, prepare that list. |

The first URL has neither a sort order nor a page number. We already have the first page we want to show, so there’s no reason to build and send it again. Sure enough, the response to the first URL contained `Page 1` and no `<hermet-patch>` to replace the list.

When we opened the second URL, the shared first page came first, followed by the second page. For this request, let’s compare what happens with and without JavaScript running in the browser.

| What we checked locally | JavaScript running | JavaScript off |
| --- | --- | --- |
| Labels in the document we received | Page 1 and Page 2 | Page 1 and Page 2 |
| List visible in the browser | Page 2 | Page 1 |
| Did the wrapper for the list remain in the DOM? | No | Yes |

Both responses had `HIT` in `x-hermet-shared-renderer-cache`. Even without JavaScript, we can read the first page we put in the shared HTML at the start. We still don’t get to read the second page in oldest-first order as we asked. Did the component’s contents arrive, and did they make it to a place where we could read them? That’s the third distinction.

The first page is readable here because the bookstore put something useful in `{listing}`. Remember what we put in the equivalent spot on the Favorites shelf? Just one line, “Checking your stars.” We can hardly show everyone’s stars up front in case JavaScript doesn’t run. Choose words that still tell readers the check is incomplete if the initial display is all they ever see.

Increasing a quantity by one in a Client Island also runs JavaScript in the browser. That’s code the bookstore wrote to handle a button. The Patcher’s job is to put content the server prepared into its destination, as we’ve just seen.

### Put the three distinctions together

Back to our opening question. Did Tanaka and Suzuki receive the same page? Line up the three distinctions and you can see why the answer changes depending on where you compare the two visits.

| Question | Where to compare | For our two visitors |
| --- | --- | --- |
| First, was it settled at build time? | The files the Builder prepared | For business hours, they get exactly the same file. |
| Second, is it shared or made per request? | The shared HTML and the components made at the Gate | Same shared HTML for the title and price. Different cart components, with two books and five books. |
| Third, did what arrived make it onto the screen? | The document received and the DOM after the Patcher has run | Even with the same contents delivered, some of them may never appear on screen if JavaScript doesn’t run. |

Two visitors opening the same URL can use identical files and shared HTML up to the point where the work becomes specific to each of them. From there, each gets their own contents. At the third step, even two people who received the very same document might see different things on screen.

### Where to start investigating

| What’s in front of you | Look here first | What to check |
| --- | --- | --- |
| The build fails. | Diagnostics in the terminal | Does the registered component name match the `data-island` in the HTML? |
| I’m a member but I get a 403. | The entry point at the Gate | Does the current membership category allow access to both the page and the submission destination? |
| The store notice stays out of date after I reload. | The D1 or KV value and `x-hermet-shared-renderer-cache` | Have you checked reading the value separately from reusing previously built HTML? |
| I see a `HIT`, yet the access time alone is new. | The location of the Server Island | Which time did you decide to share, and which to generate each time? |
| The message stays there and the list below never changes. | The response you received and the DOM | Did the contents arrive? If so, is there a matching name, and did the Patcher run? |
| A component says `Could not load.` | `data-ms` on `hermet-patch` | Did the Server Island exceed the default five-second limit or hit an error along the way? The server terminal log tells you which. The two numbers in `data-ms` are milliseconds from when the Gate received the request until the work started and until it ended (11-6, 11-7). |
| I can see other people’s records too. | The conditions used to read the table and the shared HTML | Did you select only the current member’s rows? Did any end up in the shared part? |

You can see `cache-control: private, no-store` and `x-hermet-shared-renderer-cache: HIT` together and have both be correct. The first applies to the response sent to this person. The Gate always adds it to Hermet page responses. The second records what happened to the shared part used inside that response. Look at the second header to see whether that part came from a cached copy.

When you get stuck, add one question to “Which page is it?” Are you looking into a prepared file, shared HTML, a component for this person, or the display after it’s all in place? Even at the same URL, you can choose where to look by first choosing the part you want to understand.

To see these roles in action, continue with [Chapters 10–13](../chapter-10/10-01.md). If you want to run the examples, complete the [Chapter 2 setup](../chapter-02/02-01.md) first.
