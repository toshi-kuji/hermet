## Chapter 36 review — Look up a word you heard as “ten”

It’s been a while since Aki told a customer, “That’s on the head of the book.” One day, someone comes into Hidamari Books. A friend had told them, “Even though I didn’t know the title, I found the book when they showed me a picture of a cover with a red circle in a yellow sky.” It was that sunrise cover we put in the gallery in Chapter 22. This time the visitor has come to ask how to find a word they remember hearing.

On the first screen of the dictionary at the counter are 小口, 背, 地, and 天. Each has its reading right beside it. Follow along from the top, reading aloud, and the last word is てん (*ten*).

### Two ways to search, one source for the text

Someone else comes in who didn’t hear the explanation that day. They have no idea what the word sounds like. They point to the top of the book and say, “The part with the cut edge.”

Entering “切り口” (cut edge) in “Search the definitions” leaves three candidates. They compare “at the bottom” with “at the top” and open 天. They’ve reached the same place as the first visitor. We could give both people the same answer because we included both readings and definitions in the list.

There’s something else about the design of this little dictionary that Aki likes. There’s just one place to edit the text for 天. Run a new build and both the list and the page for that word are made again from the same definition. When the new wording reaches a browser that saved the previous version is a separate question to check. The Service Worker in this version of Hermet waits to switch to a new version until all the pages opened with the previous one have closed.

### When an advantage becomes a problem in the next edition

What if Hidamari Books takes on a much bigger dictionary? Each word comes with a picture and several paragraphs of explanation. A visitor needs just one of a thousand words, yet the first thing we do is go and get the full text of all thousand. That’s quite a different burden from our four words.

One option then would be to send the readings and headwords and an index for searching the definitions first, then fetch a definition when someone chooses it. The trade-off is that if the connection drops before they have the text, they won’t be able to read the entry in their search results. Ask where people want to use the dictionary and think together about how much they’d like to take along in advance.

Likewise, our six local pairs of numbers alone can’t tell us how quickly someone in a distant town can read the dictionary. Which page did we open? Was it a first visit or had we already saved the dictionary? Even for a little dictionary we had plenty to write down alongside the numbers.

### What we checked locally and what to check in production

We checked a lot in this chapter with `hermet dev` and Chrome on our machine. Some of those results won’t carry straight over to production. Let’s write the two groups down separately before publishing.

| Question | What we found locally | What to check separately in production |
| --- | --- | --- |
| How many search results remain? | 3 for “切り口” (cut edge), 1 for “棚” (shelf), 0 for “てん” (the reading *ten*) | The same text gives the same results. Test again when you edit the definitions |
| Do audio and video play? | Both played from beginning to end in Chrome | Seeking and playing video in Safari |
| Can we request part of a file (Range)? | `hermet dev` returned the whole file with `200` | Use the same `curl` command to see if the production URL behaves the same way |
| What can we read if we lose the connection? | Six pages, the picture, and search worked. Audio and video didn’t, even after we’d played them | Follow the same steps from the first visit at the production URL |
| How long until something appears? | First content appeared in 44 to 76 milliseconds on the same computer | Values on other devices and connections from farther away |

There’s a lot in the right column even after all our local checks. Production uses a different way to serve the files and a different route to the browser. Writing down how far we got locally lets us see from the table what to try after publishing.

### Check your understanding

1. You entered `てん` and got zero results. Can you conclude that the page for 天 hasn’t been made?
2. We added “From 天 to 地” to the list and the four individual pages. Which of those six pages can’t we build until we have an actual search term?
3. You could see both the picture and the video with the server running. When you stop it, you still see the picture, but the video won’t play. What do you check first?
4. On one try the response was complete at 16 milliseconds and the first content appeared at 52 milliseconds. How long was it from the start of opening the page to the first content appearing?
5. Of the four words, you want to add a line that isn’t in the print dictionary just to the entry for 地. If you want that same sentence on the list too, where in the text we prepared would you make the change?

### Answers and explanations

1. This field searches only the paragraph with the definition inside each `li`. To follow the readings, clear your input and choose the “天（てん）” link.
2. We can make all six in advance. We first need the search term when we decide which definitions already on the list to hide.
3. Check whether the video itself was among the files to save for offline use. This version of Hermet includes the explanation page and the drawing placed on it as an image, but leaves out the audio and video contents. Playing them once while connected makes no difference. The Service Worker doesn’t save what it receives after it’s gathered the initial set and doesn’t answer playback requests with Range. If you want to show video without a connection, the Service Worker in this version of Hermet alone can’t do that.
4. 52 milliseconds. Both times start at the same point. This number alone can’t tell us whether the whole definition of 天 was readable by then.
5. In the `words` function in `src/pages/words.rs`, edit the `body` of the entry whose `id` is `bottom`, then rebuild. Check the definition in both places, on the list and on the individual page.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 36-1 | Headword | A word the dictionary takes up and defines |
| 36-3 | querySelectorAll | A method that gets all matching elements together |
| 36-3 | includes | Here, a method that checks whether a string contains a given sequence of characters |
| 36-3 | hidden in JavaScript | Where you read or set whether to hide an element |
| 36-4 | media | A setting declaring where audio or video can load from |
| 36-4 | assemble | Specifies a command to run after generating pages and before checking the files to distribute |
| 36-4 | HERMET_PRERENDER_OUT | An environment variable Hermet uses to tell us which folder temporarily holds the generated pages |
| 36-4 | preload | An attribute giving our preference for how much to load before playback |
| 36-4 | Range request | A request for just a range within a file, letting you read from partway through |
| 36-4 | Download::public_file | A way to serve an R2 file to everyone alike. Honors Range (first seen in Chapter 22) |
| 36-5 | navigator.serviceWorker.ready | Lets us wait for a Service Worker for the current page to become active |
| 36-5 | Network-First | Try the network first and look for the saved copy if that fails |
| 36-6 | performance | Access to records such as timings measured by the browser |
| 36-6 | getEntriesByType | A method for collecting records by type |
| 36-6 | responseEnd | Here, the point when the browser finished receiving the response for the page |
| 36-6 | getEntriesByName | A method for collecting records by name |
| 36-6 | first-contentful-paint | The name of the record for when the browser first drew content such as text or an image on the screen |

### On to the next chapter

Three results for “切り口.” One for “棚.” Today we entered a term and counted what was left by eye, over and over. Whenever we edit a sentence in a definition, do we have to repeat those same checks by eye? Could we write down the words to enter and the counts we expect in advance and have a program check them for us?

The store has other concerns too. A name displayed properly with a one-digit member number. Will it still look right with two digits? Next, starting with a short function, we’ll check what we expect to get out when we put something in.

Next up — Chapter 37 — Testing and debugging
