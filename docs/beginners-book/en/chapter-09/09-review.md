## Chapter 9 review — What happens when we add an article?

Aki laid two drafts on the desk. In the finished Design notes we had a page for each article and a list where we could see both at a glance. The price tag story we added later is back in the desk drawer for now.

### What we have on our computer

Choose “Read Design notes” on the home page and `/posts` opens. Two titles appear there. Choose one and you’ll go to `/posts/bookmark` or `/posts/poster`. From either the bookmark or the poster article, “Back to the list” brings you back to the same place.

When you edit a draft, try working backward and thinking about where the same words appear. For example, “The blank space on the bookmark” in the list and “The blank space on the bookmark” in the article heading both come from one title in `articles` in `src/pages/post.rs`. There’s one place to edit. Rebuild and the change reaches both spots.

What about “Back to the list”? It appears the same way on both articles, so we wrote it in `src/pages/post.html`. You don’t have to open and edit the two pieces separately.

Suppose Aki takes another look at the price tag colors outside the store and brings the third piece out of the drawer again. Where would you make a change? After adding one article to `articles` and building, check these places in order.

| Where to look | What gets added | What stays the same |
| --- | --- | --- |
| `.hermet/public/posts` | One page for the price tag article | The bookmark and poster articles |
| `.hermet/public/posts.html` | One link to the price tag article | The list itself is still one page |
| `src/manifest.rs` | Nothing | A single line for `/posts/{id}` still registers the articles |

Design notes has a place for finished HTML and a place for article data we’ll come back to edit again and again. If you want to find the last line Aki wrote, you can look in either one. If Aki asks you to add another line too, open the article data in your editor.

### Check your understanding

1. You’re changing the title “The blank space on the bookmark.” Which field in the draft do you leave alone if you want to keep the path you’ve already given people?
2. You add a third article to `articles` and build without changing any other files. How many `.page` lines are in the manifest, how many HTML pages does the build make, and how many links are in the list? Count only the links for article titles.
3. You opened `/posts/missing` in the browser and got a `404`. Then you added that path to the list of paths to make at build time without adding a draft, and the build stopped partway through. What’s different about the two cases?
4. Someone asks, “I could open the home page, but I can’t find its HTML in `.hermet/public`.” Which line in which file would you read with them?
5. You’ve removed the button component from the home page and deleted `Counter` from `src/components/mod.rs`. Yet there’s still a line in the article page’s `<head>` that loads JavaScript beginning with `counter.`. Where would you check?

### Answers and explanations

1. Keep `"bookmark"` in `id`. Change only `title`, which holds the title. We pass `id` to the function that puts the path together, so changing the heading leaves the destination alone.
2. We still have four `.page` lines. The build goes from four HTML pages to five, one About page, one list, and three articles. The list goes from two links to three. Adding a link doesn’t increase the number of pages for the list itself.
3. Open a page the finished site hasn’t prepared and the browser gets a `404`. In the build example, there was no article to match a path we planned to make, so `load` returned `Ok(None)`. The build stops there. Fix the mismatch between the path and the article data, then build again.
4. Read the `"/"` line in `src/manifest.rs`. It ends in `.until_deploy()`, so the home page can have its HTML made after a request arrives. It’s perfectly possible to read it even if there was no file at build time.
5. Check whether `counter.html` is still in `src/components`. JavaScript for components that run in the browser normally loads through `{hermet:head}` on every page. Even after we removed the type from `mod.rs`, the `<script>` in the file kept getting sent out. Delete `counter.html` and rebuild, and even the `.hermet/public/assets` folder goes away.

### Key terms

| First seen | Term | What to remember |
|---|---|---|
| 9-1 | Technical blog | A place to publish articles about how you made things and what happened when you tried them out |
| 9-1 | Static site | A site where you prepare finished HTML files ahead of time and serve them to readers |
| 9-2 | `--no-build` | Tells `hermet dev` to use existing build results without building again |
| 9-3 | `prerender-manifest` | Hermet’s record of the files it made by prerendering and related details |
| 9-5 | `prerender_each` | A method that uses a function to gather paths and makes a page for each one at build time |
| 9-7 | SSR | Making HTML on the server after receiving a request. First appeared in Chapter 1. |
| 9-7 (sidebar) | `Template` | A condition a type satisfies (a Rust trait) that says Hermet can make HTML from its values |
| 9-7 (sidebar) | `PageMain` | The type a layout uses to receive the value for a page’s main content |
| 9-7 (sidebar) | `into_markup` | A method that uses the page value to assemble the HTML for the main content that goes in the layout |
| 9-7 (sidebar) | `PageMarkup` | The type for the main content HTML assembled for the layout |

### On to the next chapter

Even if ten people come to read the bookmark article, we still have just the one page made during the build. It’s ready before the first reader arrives, and we can give the tenth reader that same page. That’s our answer to the question we asked in 9-1.

How about the home page? There was no file for it among the ones the build made. Yet open it as often as you like and the same words come back, “Hidamari Books.” Was it made each time we opened it or made the first time and kept for later?

The words of the heading are the same whenever we make it, so comparing them won’t tell us. To spot the difference, we need something that changes each time we make the page. In the next chapter we’ll use the time as our clue.

Next up — Chapter 10 — Speeding up a site with caching
