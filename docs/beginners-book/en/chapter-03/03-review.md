## Chapter 3 review — When the store asks you to change closing time

You’re at the bookstore counter looking over the local page with Aki, the owner, when a customer stops by on the way home from the reading group. “It’s so handy to be able to look up the hours right away. I wish you were open a little later on Fridays.” Aki thinks it over for a while and decides that starting next month, the store will stay open until 7 p.m. on Fridays only.

Which bookstore file should you open? Even if the name doesn’t come to you right away, you have two ways to find it. One follows the order in which the customer read the pages. The other follows the order in which we made them.

### Follow the customer’s path

The customer clicked “View business hours” below the “Hidamari Books” heading. That link goes to `/hours`. Remember, that tells us as far as where the request goes.

Next, find `"/hours"` in the manifest. On the same line you’ll find `"pages/hours.html"`. Now you’ve reached `src/pages/hours.html`, where the closing time is written. Even when the store has dozens of pages, you can use the path of the page you’re looking at to get back to the source.

### Follow the order we built it in

We made the file with the hours first. Then we chose which path would open it, and finally we put a link on the home page. This request changes the hours we wrote in that first file. Both the location and the way to get there can stay as they are.

So will changing “6 p.m.” to “7 p.m.” do the job? That would make even people coming on other days think they had until seven to get there. We could keep the current line and write “Open until 7 p.m. on Fridays” below it. We’d also want to check the date next month when that starts with Aki. It’s the same idea as when we thought about a notice just for June 15 in 3-8.

Once you’ve thought it through, close the file as it is. The bookstore in this book will keep the “10 a.m. to 6 p.m.” notice in the next chapter, too.

### Check your understanding

1. The page says “Hidamari Books” and the browser tab says `hidamari`. How do the sources of the words in the heading and on the tab differ?
2. You can read the business hours by opening `/hours` directly. But when you click “View business hours” on the home page, you get to the introduction to the store. Which file would you open, and where would you look first?
3. “Home” and “About” appear under the hours even though you didn’t write them in `hours.html`. Where did they get added?
4. After `hermet check` passed, `hermet check --full` gave you `no field`. The arrow points to a Rust file. What you edited just before that was HTML. Which two things do you compare? And why did the check without `--full` miss the mistake?
5. You changed the opening time, saved, and reloaded right away, but you still saw the old time. Before saving again, which window do you look in and what do you look for?
6. Right after `hermet build`, both `src/pages/hours.html` and `.hermet/public/hours.html` say “10 a.m. to 6 p.m.” Which one do you add the Friday hours to? What will get added to the other one, and when?
7. While adding the Friday notice, you left a note in an HTML comment in `hours.html`. But you forgot the final `-->`. Which will catch that, `hermet check` or `hermet check --full`?

### Answers and explanations

#### 1. The name in the heading and the name on the tab

The store name prepared in `src/pages/home.rs` goes into `{message}` in the heading in `src/pages/home.html`. The text for the tab stays in the common `src/components/layout.html`. Even if we change the heading, we haven’t asked for the same value to go on the tab.

#### 2. Start where you clicked “View business hours”

Find “View business hours” in `src/pages/home.html` and check whether the `href` on the same line is `/hours`. Knowing you could read the page by going there directly narrowed the first check to the destination of the link. If you saw the introduction even when opening `/hours` directly, you’d also check which file you specified to the right of the path in `src/manifest.rs`.

#### 3. Look outside the three lines you wrote

The clue is `.layout(layout)` in the registration for the hours in the manifest. The short piece you wrote with the business hours goes into the layout that includes the common links.

#### 4. Read two names at the tip of the arrow

Compare the field name in `HomeView` on the Rust side with the name inside the curly braces in HTML, character by character. The `hermet::template!` line the arrow points to has the clues you need to find both things to compare.

Without `--full`, `hermet check` skips compiling the store’s Rust code. The instructions for filling the blanks in the template from the fields are made by `hermet::template!` during compilation. That’s why only the check with `--full`, which goes through compilation, catches the name mismatch.

#### 5. Read down from the file you just saved

Look in the server window. Starting where the name of the file you changed appears, look down for the next `Ready:`. If it’s there, reopen `/hours` at the URL that window gives you. Remember that the `Ready:` from the previous build can still be on screen.

#### 6. Choose the one that will survive the next build

Edit `src/pages/hours.html`. The next build will use it to remake a whole page including the layout at `.hermet/public/hours.html`. The Friday notice will go there, too. Remember that with `hermet dev` running, a build started automatically after we saved. After we ran `hermet check --full`, on the other hand, `.hermet/public/hours.html` had been cleared away. Since the contents of `.hermet` get recreated, always edit the copy in `src`.

#### 7. Both checks will catch it

Even without `--full`, `hermet check` spots an unclosed comment right away as an `html.comment` error. It can read the way the HTML is written without compiling Rust. The check with `--full` runs that same check and goes on to `cargo check`, so it’ll catch it as well. In this book we use `hermet check --full` to cover both at once.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 3-1 | Layout | A template for the whole document shared by pages |
| 3-1 | Component | A piece set apart as a unit for putting a page together |
| 3-1 | Manifest | Where you register things like which paths go with which pages in Hermet |
| 3-2 | Home page | The entrance to a site |
| 3-2 | Tag | A mark indicating things like the start or end of a piece of HTML |
| 3-3 | Field | One named slot in a struct |
| 3-3 | String literal | The part of a program where you write out a string itself |
| 3-5 | Comment | An explanation for a person reading a program |
| 3-5 | Prerendering | Making the HTML for display at build time before a request arrives |
| 3-6 | Attribute | A setting added to an HTML tag |
| 3-6 | href | The attribute that specifies where a link goes |
| 3-7 | Reference | Something pointing to a value located elsewhere |
| 3-7 | hermet check | Checks settings and how HTML and CSS are written without compiling the store’s Rust code. Add `--full` and it follows that with cargo check. |
| 3-7 | cargo check | Compiles a Rust program to check it without producing a file you can run |
| 3-7 | hermet build | Makes the files a site needs to run, including Workers and pages |

### On to the next chapter

We made the business hours page so anyone who knows the address can open it directly. But as we saw in 3-8, the `127.0.0.1` in our local address points right back to your friend’s own phone when they use it there. The store in this chapter ran only on your computer.

“If you’re open until six, I should be able to stop by after the reading group.” After that, one more question comes in from your friend. “By the way, who runs the bookstore? What are they like?”

In the next chapter, we’ll add one line to the home page with a personal introduction from Aki. Then we’ll think about putting that page on Cloudflare so your friend can open it, too. Who will look after the bookstore pages, where will we put them, and which URL will we give people? Let’s work it out together while we can try things as many times as we like on our local store.

Next up — Chapter 4 — Publishing your site on the internet
