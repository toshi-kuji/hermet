## Chapter 12 review — When is “just once”?

While putting away the picture book box, one thin book turns up at the bottom. If the original browser tab is still open, one more click updates the count; once the tab is closed or reloaded, the count resets to 0.

Let’s review what “just once” meant at each level in this chapter.

### Comparing times written vs. times executed

| Action | Count | Where to check |
|---|---|---|
| Writing the button HTML | 1 place | `<button>` in `src/components/counter.html` |
| Placing it on the page | 2 places | Two `{counter}` lines in `src/pages/home.html` |
| Running `let count = 0;` | Once per `<x-counter>` (2 total) | Inside `connectedCallback` |
| Incrementing and updating DOM | Once per click (3 picture books, 1 chapter book) | Two lines inside the `click` listener |

Opening a second tab runs the same setup once per `<x-counter>` all over again in that tab.

### What changes on whose screen?

| Counter | Whose screen? | What changes? | Where the state lives |
|---|---|---|---|
| Chapter 12 — Counting button | Only the tab where the user clicked | The displayed count of the clicked `<x-counter>` | Only a JavaScript variable in that tab (never reaches the server, other tabs, or the same tab after reload) |

We will compare this baseline row against Chapter 19 (database persistence), Chapter 30 (shared counter), and Chapter 31 (real-time updates).

### Key operational caveats for Client Islands

- Even though HTML and `<script type="module">` live together in `counter.html`, Hermet extracts the script into a separate `/assets/counter.<hash>.js` file at build time.
- Component CSS class names are hashed at build time, so never select elements by class name from JavaScript (use tag names or `data-*` attributes).
- Extracted JS files are public assets readable by anyone, logged in or not; never include secrets or member-only logic.

### Check your understanding

1. If you move `let count = 0;` to the top of the click handler, what three numbers appear on screen across three clicks?
2. Clicking “Picture books” works properly, but clicking “Chapter books” updates the “Picture books” number. Which variable’s setup line should you check first?
3. After switching from Light DOM to declarative Shadow DOM, the button looks identical but stops responding to clicks. Where must `querySelector` start searching?
4. Tab A shows “Picture books: 3”. Opening the same URL in Tab B may reuse the cached JS file, yet Tab B starts at `0`. Why?
5. Aki asks if several staff members can click on separate screens to track one combined total. Can this chapter’s button do that on its own?

### Answers and explanations

#### 1 It displays `1`, `1`, `1`

Each click resets `count` to `0` before adding `1`. Move `let count = 0;` back into `connectedCallback` so the variable persists across clicks.

#### 2 Check the line defining `shown`

If `shown` uses `document.querySelector("span")`, both buttons write to the first `<span>` in the document (Picture books). Confirm it uses `this.querySelector("span")`.

#### 3 Start from `this.shadowRoot`

Elements inside `<template shadowrootmode="open">` require `this.shadowRoot.querySelector` (for both `shown` and `button`) instead of `this.querySelector`.

#### 4 The JS file does not store runtime variable values

The JS file holds only the code (`let count = 0;` and the click logic). Tab A’s runtime value `3` is never written back into the JS file, so Tab B initializes its own variables at `0`.

#### 5 Not automatically on screen

This button sends nothing to the server, so separate screens cannot aggregate counts automatically. Staff could sum their individual totals manually on paper, while automatic aggregation requires the server-backed counter in Chapter 30 (and real-time sync in Chapter 31).

### Key terms

#### Working with numbers in JavaScript

| First seen | Term | Summary |
|---|---|---|
| 12-1 | Addition assignment | Operator (`+=`) that adds the right-hand value and stores the result back in the variable |
| 12-1 | const | JavaScript declaration preventing reassignment of a variable name |
| 12-1 | String in JavaScript | Built-in function converting a value to a string |
| 12-1 | JavaScript module | Scoped script unit (`<script type="module">`) that runs after HTML parsing completes |

#### Elements on the page and how they look

| First seen | Term | Summary |
|---|---|---|
| 12-1 | span | Inline HTML element wrapping part of a paragraph without breaking lines |
| 12-1 | document | Object representing the entire loaded HTML document (DOM) |
| 12-1 | querySelector | Method returning the first element matching a CSS selector |
| 12-1 | textContent | Property for reading and writing an element’s plain text |
| 12-5 | font-size | CSS property setting text size |

#### Listening for a button click

| First seen | Term | Summary |
|---|---|---|
| 12-2 | Event | Mechanism notifying JavaScript of user actions such as clicks |
| 12-2 | Arrow function | JavaScript function syntax written with `() => { ... }` |
| 12-2 | addEventListener | Method registering a callback function on an element for a given event |

#### Custom elements and their behavior

| First seen | Term | Summary |
|---|---|---|
| 12-3 | Client Island | Component in `src/components/` pairing HTML with one `<script type="module">` extracted at build time |
| 12-4 | Custom element | HTML element with a developer-chosen hyphenated tag name and custom behavior |
| 12-4 | this | Inside `connectedCallback`, the specific custom element instance being initialized |
| 12-4 | customElements | Browser registry managing custom element definitions |
| 12-4 | define | Method pairing a tag name with a behavior class |
| 12-4 | Class | JavaScript definition describing behavior shared by instances of a type |
| 12-4 | HTMLElement | Base class for HTML elements |
| 12-4 | extends | Keyword specifying the superclass to inherit from |
| 12-4 | connectedCallback | Lifecycle method called by the browser when a custom element connects to the DOM |

#### Looking inside a custom element

| First seen | Term | Summary |
|---|---|---|
| 12-6 | Light DOM | Elements placed directly inside a custom element, reachable from the main document tree |
| 12-6 | Shadow DOM | Encapsulated DOM subtree attached to an element, isolated from document-level selectors |
| 12-6 | shadowrootmode | Attribute on `<template>` specifying how to attach a Shadow DOM to its parent |
| 12-6 | Declarative Shadow DOM | Creating a Shadow DOM directly in HTML via `<template shadowrootmode="open">` |
| 12-6 | shadowRoot | Property exposing an open Shadow DOM’s root node to JavaScript |

### On to the next chapter

We now have all three building blocks: Shared Renderer cache (shared), Server Island (per-request), and Client Island (in-browser interaction). In Chapter 13, we assemble a Hidamari Books product page to practice choosing the right rendering model for each part of a page.

Next up — Chapter 13 — Choosing how to display each part of a page
