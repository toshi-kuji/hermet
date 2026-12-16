## Chapter 8 review — Trace the sunset back to its source

“Could you show me one more time what to edit to change each part? I’d like to be able to do it myself next time.”

After closing time, Aki opens a notebook. Let’s review how each file in the portfolio divides responsibility by tracing the sunset illustration from asset to layout.

### Separation of responsibilities across files (tracing the sunset image)

Four files work together to render a single card on the Work page:

| File | Responsibility | Example edit |
| --- | --- | --- |
| `static/evening.svg` | The sunset image itself (colors and coordinates) | Redraw the sunset color or height without touching `morning.svg` |
| `src/pages/home.rs` | Pairing image URL, `alt`, title, and note (`Work`) | Edit copy or fix a mismatched image/note pair |
| `src/pages/home/work.html` | Single-card structure and styles (`.sheet`, `.art`, `.note`) | Adjust card padding or `max-width: 100%` across all cards |
| `src/pages/home.html` | Multi-card arrangement (`@media` + CSS Grid 1- vs. 2-column) | Change the breakpoint or column `gap` |

Separating assets, data, card structure, and list layout keeps each change localized.

### Where to edit for common change requests

Two common maintenance scenarios illustrate how to locate the right file:

1. **“The poster title is wrong in the list.”**
   - If the reader checked the exhibition handout (`/works.txt`), edit `public/works.txt`.
   - If the reader checked the portfolio’s card list (`/`), edit `title` in `src/pages/home.rs`.
2. **“Move the sunrise higher in the morning poster.”**
   - Edit `static/morning.svg` and rebuild. Confirm that the build generates a new hashed filename and updates the card’s `src` attribute together so browsers do not reuse the stale cached image.

### Check your understanding

1. Both the artist’s page and the Work page say “Hidamari Books on Paper” at the very top. Where would you change that to “The Hidamari Books portfolio” while leaving the original title on the tab?
2. We gave the notes about the work and the credit the same class name, `note`. Why did they get different colors?
3. The path printed on the exhibition handout is `/works.txt`. To rewrite a line of description, would you edit `public/works.txt` or `.hermet/public/works.txt`? Think about what happens on the next build too.
4. At a width of 360 pixels, the text fits on the card but the picture spills off the white paper. Which file would you open, and which two spots would you compare?
5. How are the pieces arranged at 639 pixels and at 640 pixels? Did we have to change the order of the Rust array to change the arrangement?

### Answers and explanations

#### 1. Keep the tab title

Edit only the link text inside `<header>` (within `<body>`) in `src/components/layout.html`. Leave `<title>` inside `<head>` unchanged so the browser tab keeps the original title.

#### 2. Same name, different colors

They are local classes defined in separate `<style>` blocks (`work.html` and `footer.html`). Hermet appends a per-file hash suffix to both the HTML `class` attribute and the CSS selector (both cards generated from `work.html` share the same suffix).

Even though the built `/about` page’s `<head>` includes the card CSS rules, only the footer’s hashed class matches the green rule.

#### 3. Where your edit survives a rebuild

Edit `public/works.txt`. Each build copies it into `.hermet/public/works.txt` for serving.

Editing `.hermet/public/works.txt` directly neither updates the running `hermet dev` server (which ignores `.hermet`) nor survives the next build, which wipes and recreates `.hermet/public`.

#### 4. The picture arrived, but the right side is out of sight

Inspect `class="art"` on `<img>` and `.art { max-width: 100%; }` in `src/pages/home/work.html`. At 360px wide, subtracting 64px of total content and card padding leaves 296px for the image; without `max-width: 100%`, the 480px SVG overflows.

If the title and blue sky appear and the sunset shows in a wider window, the issue is layout width rather than the image filename.

#### 5. The order of the cards and how many fit side by side

At 639px, the cards stack in 1 column (evening below morning); at 640px, they sit in 2 columns (evening to the right of morning). No Rust array change is required: Rust always outputs morning then evening, and `@media (min-width: 640px)` with CSS Grid in `src/pages/home.html` switches the layout in the browser based on viewport width.

### Key terms

| First seen | Term | What to remember |
|---|---|---|
| 8-1 | Portfolio | A collection of things you’ve made to show people your work |
| 8-1 | `<main>` and `{main}` | The HTML tag that wraps the main content and the spot where the layout receives it |
| 8-2 | Header and footer | Information and directions at the beginning and end of a page |
| 8-2 | `<head>` and `<header>` | Document information for the browser and the part readers see at the top of the page |
| 8-3 | Card and `<article>` | A unit you can take out and still read the title and note together, and the tag that wraps it |
| 8-4 | `src/global.css` | The file where we set the paper color and content width across the site |
| 8-4 | `{hermet:head}` | The spot for the CSS Hermet gathers and other items |
| 8-4 | Pixel | A unit of length in CSS, written `px` |
| 8-5 | Class name and selector | `note` is the name we gave in HTML. `.note` selects that name in CSS. |
| 8-5 | Local class | A class Hermet distinguishes by the HTML file it belongs to |
| 8-6 | `static` | Where to put images and fonts that get distribution names during the build |
| 8-6 | SVG | An image format that uses text to describe shapes and positions |
| 8-6 | `hermet::static_url!` | A macro that takes a name inside `static` and returns the location for distribution as a `Url` |
| 8-6 | Hash | The marker calculated from the picture’s contents and included in its distribution name |
| 8-7 | Fixed URL | A URL that brings people to the same place even after you edit the contents |
| 8-7 | `public` | Where to put files to serve under their original names |
| 8-8 | Responsive design | Adapting the presentation to conditions such as the available width |
| 8-8 | `@media` | A way to use the CSS inside a block when a condition holds |
| 8-8 | CSS Grid | A way to arrange content in rows and columns. We used two columns for the work. |

### On to the next chapter

While the portfolio presents short notes beside each piece, longer stories such as design notes or behind-the-scenes write-ups belong on dedicated article pages. Because finished articles do not change per request, their HTML can be pre-rendered ahead of time before any visitor arrives.

In the next chapter, we build a **static site** that pre-renders all HTML at build time and examine the distinction between editing time and reading time.

Next up — Chapter 9 — Building a static site
