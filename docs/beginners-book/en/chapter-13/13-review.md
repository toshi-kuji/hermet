## Chapter 13 review — Read a page from Hidamari Books again

In Chapter 1, we saw that sharing a local file path does not let a friend view your page. Even when you share a website URL, however, the other person does not necessarily see the exact same screen. Using the three mechanisms built in this chapter, we can specify exactly which parts of a page are shared and which parts differ.

### Classifying Figure 1-1 into Shared HTML, Server Island, and Client Island

Consider the Chapter 1 product page (Figure 1-1) after Tanaka clicks “+” once to set the quantity to 2:

```text
Hidamari Books                       Hello, Tanaka
                                     Cart (2)

Rust for Beginners
Author   Taro Yamada
Price    ¥2,800
In stock

Quantity  [ − ]  2  [ + ]            [ Add to cart ]
```

Figure 13-9  Tanaka’s screen has a 2 under the greeting and a 2 under the book. Tanaka hasn’t pressed “Add to cart” yet.

When Tanaka sends this URL to Suzuki—who is signed in under Suzuki’s own account with 5 books in the cart—Suzuki’s screen splits into three categories:

- **Shared HTML (Shared Renderer)**: The title (*Rust for Beginners*), author (Taro Yamada), price (¥2,800), and stock label are identical for all visitors and belong in shared cached HTML (as verified in 13-1).
- **Server Island (Gate)**: “Hello, Suzuki” and “Cart (5)” are generated per request after identifying the user, just like the access time in 13-2. The shared HTML placeholder never contains the previous visitor’s name.
- **Client Island (Browser)**: The quantity below the book lives only in Tanaka’s browser state and is not in the URL—just as the second tab started at 0 in 13-4. Suzuki starts at the initial default (1 copy).

In Chapter 13 we implemented two books starting at 0 copies plus an access-time Server Island; sign-in and cart persistence are not built yet. In Figure 13-9, the top “2” (cart count) is server-held state, while the bottom “2” (quantity) exists only in Tanaka’s browser until “Add to cart” is pressed.

### Verified answers to the three questions from 1-8

We verified the three design questions from Section 1-8 through code and experiments:

1. **Sharing**: Is this information the same for everyone?
2. **Personalization**: Does this information vary from one person to the next?
3. **In the browser**: Can the browser handle this entirely on its own?

Key findings and two refinements added in this chapter:

- **Verification results**: Shareable titles and prices were reused from shared HTML cache (13-1); per-request access times were generated in a Server Island (13-2); in-browser quantity updates ran in a Client Island with zero server requests (13-3).
- **Refinement 1 (broadened personalization)**: Data that varies per request for the same user—not only per user—also belongs in a Server Island.
- **Refinement 2 (lifecycle transitions in one UI slot)**: The initial `0` lives in shared HTML, post-click quantities live in a Client Island, and cross-device persistence moves the same quantity to server storage + Server Island.

### Dividing responsibilities for “Add to cart” between browser and server

Returning to the “Add to cart” workflow from 1-1 and 1-2, responsibilities divide cleanly:

- **Browser**: Captures the click and sends the selected book ID and quantity to the server.
- **Server**: Identifies the user, validates that the book exists, checks quantity bounds, stock availability, and authoritative price, and updates the cart—never blindly trusting client-submitted display values.

If an item is out of stock, “Cart (2)” remains unchanged and the server reports the error. In terms of the three questions, choosing a quantity is an in-browser concern, but clicking “Add to cart” promotes it to per-user server state requiring server validation.

### Check your understanding

1. You see the same price in two tabs. Is that enough to tell you we reused HTML we made once? What could you record alongside it to make that easier to check?
2. The shelf creation times match. The access times differ. In each of the two tabs you chose one copy of *Introduction to Cloudflare*. Does ending up with 1 copy in both mean the pages share the chosen quantity?
3. You set *Rust for Beginners* to 2 copies, folded the quantity section away, and opened it again. There were still 2 copies. After reloading the page and opening the same section, you had 0 copies. What was different?
4. Even after opening both sections there’s just one row recording a request for the JavaScript file that handles quantities. Why, when the second book has buttons, too?
5. The message “The access time will appear here.” stayed on the screen. Did the server fail to make the time? Where should you look, and what should you look for?
6. Someone suggests putting the chosen quantities in the shared HTML so we can read them back on another device when we get home. Can we count on seeing the same thing the next day that way? Name two problems.
7. Remember the star for favorites we considered in 1-8. Someone asks, “I’d like it to change color on the spot when I press, and still be starred when I open it on my computer at home.” Answer the three questions one by one. What goes where?

### Answers and explanations

#### 1 The price and the shelf time

No—regenerated HTML shows the same price if the price has not changed. Embed a creation timestamp read only when generating the HTML, wait a few seconds, and reload to compare. Locally you can also check whether the `x-hermet-shared-renderer-cache` response header is `HIT` as in Chapter 10 (in production, values other than `MISS` and `HIT` can appear, so read it alongside the timestamp).

#### 2 One copy each

No. The second tab started at 0 copies; each tab updated its own independent state and happened to reach 1. Comparing states with different quantities makes the independence clear.

#### 3 Open the section you closed

Toggling `<details>` keeps the same `x-counter` instance in the DOM, preserving `count`. Reloading creates a fresh instance initialized to `count = 0` with no mechanism to restore the previous 2.

#### 4 One file for both books

Both books share the same `x-counter` custom element definition, so the JavaScript module only needs to load once. Each `<x-counter>` instance holds its own `count`.

#### 5 Look for the time that arrived

Not necessarily. Inspect the page’s Response in DevTools → Network to check whether a trailing `<hermet-patch>` element containing the timestamp arrived. Even when the server sends it, if Patcher does not run in the browser, `<hermet-patch>` stays `hidden` and the placeholder remains.

#### 6 Sharing and saving

First, other visitors would receive that user’s selected quantities. Second, cached shared HTML can be cleared on deployment and cannot guarantee next-day persistence. Per-user server storage with authentication is required.

#### 7 Where the star goes

Immediate color toggling on click answers “yes” to the browser question (Client Island). Persisting the star across devices answers “yes” to personalization (identify the user, store on the server, and read back in a Server Island). The star icon markup and placement slot answer “yes” to sharing (shared HTML). All three mechanisms coexist in one UI element; server-side persistence is implemented in Chapter 27.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 13-3 | hidden | An HTML attribute that keeps the element out of view for now |
| 13-3 | block | Here, a value of display that lays an element out with a line break before and after it |
| 13-3 | `+` | In a selector, picks the immediately following element with the same parent |
| 13-5 | Lazy loading | Waiting to load something until around the time we need it |
| 13-5 | `<details>` | A tag that lets us open and close its contents |
| 13-5 | `<summary>` | The tag for a heading that stays visible even when the contents are closed |
| 13-5 | for | An attribute that gives the name of the custom element that needs this JavaScript |
| 13-5 | load | An attribute that says when to start loading this JavaScript |
| 13-5 | visible | A setting to begin loading when the target comes near the visible area |
| 13-6 | Patcher | A small piece of JavaScript in the browser that moves the contents of a later `hermet-patch` to the spot marked by `data-island` |
| 13-7 | State | Information we hold to help decide what to do or show later |

### At the end of Volume 1

Volume 1 covered web page delivery in three stages:

- **Chapters 2–4**: Running a local dev server and preparing to publish on the internet.
- **Chapters 5–9**: Rendering data into templates, list/detail pages, styling, and build-time static pages.
- **Chapters 10–13**: Choosing caching policies, Server Islands, and Client Islands.

We observed four moments when HTML/DOM is produced or updated: at build time (Chapter 9), on the first request (Chapter 10 and 13-1), on every request (Chapter 11 and 13-2), and on browser interaction (Chapter 12 and 13-3). The answer to Volume 1’s central question—“How much of a product page can we share?”—is: share everything common to all users in Shared HTML, render per-user/per-request data in Server Islands, and handle local UI interactions in Client Islands.

### On to the next chapter

Every page built in Volume 1 flowed in one direction: server to browser. As seen in 13-7, we do not yet have a way for users to send their own input back to the server.

For example, when a customer wants to ask Hidamari Books “What time does the reading group start?”, that message does not exist in the initial page—it is user-entered data sent from the browser. Volume 2 reverses the direction, starting with HTML forms in a brand-new project (marking the end of `clicks`).

Next up — Chapter 14 — Your first form
