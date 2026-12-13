## Chapter 8 review — Trace the sunset back to its source

“Could you show me one more time what to edit to change each part? I’d like to be able to do it myself next time.”

It’s closing time and Aki has opened a notebook. When you started the portfolio, all you had on the desk was one big poster and one little bookmark. Now you can compare the two in your own browser, side by side or one above the other.

Look away from the bookmark for a moment and try explaining to Aki how the portfolio in front of you fits together. Which parts would you explain by pointing to both the morning and evening pictures? Which ones would have you pointing just to the evening picture?

### Work back from the sunset

We wrote the color unique to the setting sun and the position where it sinks behind the hill in `static/evening.svg`. The sunrise picture has a file of its own. You can redraw one picture and leave the other alone.

We paired that picture with “A bookmark for the way home” when we made one `Work` in `src/pages/home.rs`. We put the words to read when the picture isn’t visible in the same place. If you saw the setting sun but the note talked about the morning reading group, that pairing would be the first thing to check.

Open `src/pages/home/work.html` and you won’t find a single word of either the morning or the evening title. What you’ll find is the pattern for one card. Each picture goes on white paper with a heading and note below. Since only the home page uses this component, we put it in the `home` folder. We edited this file once to make both pictures fit in a narrow space.

Only when you get to explaining how the two cards sit side by side or one above the other do you open `src/pages/home.html`. Search a single card as long as you like and you won’t find anything about how many cards should go next to each other. The list that arranges the cards made that decision.

### Where would you make these changes?

Two letters arrive on Aki’s desk. One says, “The poster title is wrong in the list on the exhibition handout.” The other asks, “Could you show the sun a little higher in the sky on the morning poster?”

In the first letter, the word “list” stands out. We wrote the titles in different places for the page with the cards and for the text-only list. First ask which one the writer saw. If they opened `/works.txt` from the exhibition handout, check `public/works.txt`. If they opened the regular Work page, look at `title` in `home.rs`.

The second letter is for the artist. When Aki redraws the picture, is the inside of one card the only place we’ll see a change? Even a browser that saw last week’s Work page should get the new name with its new hash when it opens the new page. After the build, check both the newly generated page and the picture.

### Check your understanding

1. Both the artist’s page and the Work page say “Hidamari Books on Paper” at the very top. Where would you change that to “The Hidamari Books portfolio” while leaving the original title on the tab?
2. We gave the notes about the work and the credit the same class name, `note`. Why did they get different colors?
3. The path printed on the exhibition handout is `/works.txt`. To rewrite a line of description, would you edit `public/works.txt` or `.hermet/public/works.txt`? Think about what happens on the next build too.
4. At a width of 360 pixels, the text fits on the card but the picture spills off the white paper. Which file would you open, and which two spots would you compare?
5. How are the pieces arranged at 639 pixels and at 640 pixels? Did we have to change the order of the Rust array to change the arrangement?

### Answers and explanations

#### 1. Keep the tab title

Edit the link text inside `<header>` in `src/components/layout.html`. The clue is that you want to change the words people can click on the page. You’ll find the original title a little higher up in the same file too, but that’s the `<title>` inside `<head>`. Leave the upper title in place this time and avoid replacing both at once.

#### 2. Same name, different colors

We wrote the rules inside the separate `<style>` blocks in `work.html` and `footer.html`. For each file, Hermet adds matching suffixes to the HTML class name and the name the CSS selects. Both cards came from the same file, so they get the same suffix.

The CSS that actually went into the artist’s page even included the color for the cards. Still, of the paragraphs we were looking at, only the credit turned green. Even when both rules arrive on one page, we can get different colors if the rules clearly select different things.

#### 3. Where your edit survives a rebuild

Edit `public/works.txt`. Each build uses it to create `.hermet/public/works.txt`, which is what goes to the browser.

If you edit only the latter, your change won’t appear on the screen. What `hermet dev` serves is the copy it made when it started or picked up a change. The next build recreates all of `.hermet/public`, so your edits disappear. Before checking the screen, make sure the words you changed are in the source file, `public/works.txt`.

#### 4. The picture arrived, but the right side is out of sight

In `src/pages/home/work.html`, look at `class="art"` on the image and `max-width: 100%` in the `.art` rule in the same file. We left 16 pixels of padding inside the content and another 16 inside the card. That adds up to 64 for both sides together, so at 360 pixels wide we have 296 pixels for the picture.

If the title and the blue sky have arrived and you can see the sunset in a wide window, start by thinking about how much room the picture has before hunting down the image filename.

#### 5. The order of the cards and how many fit side by side

At 639 pixels there’s one column with evening below morning. At 640 pixels there are two columns with evening to the right of morning. In `src/pages/home.html` we set two columns on the space that holds both cards. In both cases what comes from Rust is morning followed by evening.

You can change the window width after you open the portfolio. The browser already has both cards and can choose how to show them again for the current width. Aki doesn’t have to write two sets of descriptions for people reading in wide windows and people reading on the train home.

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

A few days later, the customer who first noticed the sunset on the bookmark returns to the store. This time the question has nothing to do with the picture. The customer turns the bookmark over. “You’ve printed your business hours on the back here, right? And just below there’s room to write the title of a book. Did you leave that space for us to fill in?”

Aki would love to take the time to talk about the blank space on the bookmark and all the attempts it took to get the lettering in just the right place on the poster. Put all that under the short description of a piece and the next picture would be a long way down. What if we left the pictures together in the portfolio just as they are and gave the stories of making them a separate home, one article at a time?

Suppose ten people come one after another to read a story Aki has finished writing. Could we have the HTML for the tenth reader ready before the first one arrives? In the next chapter we’ll look at two points in time, when Aki revises an article and when a customer reads it.

Next up — Chapter 9 — Building a static site
