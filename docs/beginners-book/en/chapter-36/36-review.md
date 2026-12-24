## Chapter 36 review — Look up a word you heard as “ten”

It’s been a while since Aki told a customer, “That’s on the head of the book.” One day, someone comes into Hidamari Books. A friend had told them, “Even though I didn’t know the title, I found the book when they showed me a picture of a cover with a red circle in a yellow sky.” It was that sunrise cover we put in the gallery in Chapter 22. This time the visitor has come to ask how to find a word they remember hearing.

On the first screen of the dictionary at the counter are 小口, 背, 地, and 天. Each has its reading right beside it. Follow along from the top, reading aloud, and the last word is てん (*ten*).

### Two lookup paths from a single data source

Including both readings and definitions on the list page lets users reach the same headword either by scanning readings or by filtering definition text.

- **Multiple lookup paths**: Even without knowing the reading, entering “切り口” (cut edge) in “Search the definitions” narrows the list to three candidates, allowing the user to compare “at the bottom” and “at the top” and open 天.
- **Single source of truth**: Each entry’s text is maintained in one place (`src/pages/words.rs`). Rebuilding regenerates both the list page and the individual entry page from the same definition.
- **Service Worker version switching**: When updated text reaches a browser that cached an earlier version must be verified separately. The Service Worker in this version of Hermet waits to activate a new version until all tabs opened with the previous version have closed.

### Design trade-offs at larger scale and recording test conditions

Embedding all definitions on the list page and precaching everything works well for four entries, but creates an initial loading burden as the dataset grows.

- **Scaling to larger dictionaries**: If the dictionary grows to 1,000 entries with an image and multi-paragraph definitions each, downloading the full text upfront for a user who needs only one entry becomes inefficient. Sending only headwords, readings, and a search index first—then fetching definitions on demand—is an alternative, with the trade-off that entries cannot be opened if the connection drops before they are fetched. Define the precaching boundary based on where the site will be used.
- **Recording measurement conditions**: Six local timing pairs alone do not predict load speed on distant networks or other devices. Always record the target page and cache state (first visit vs. already precached) alongside the numbers.

### Verified locally versus items to verify in production

Among the items verified with `hermet dev` and local Chrome, behaviors that depend on hosting infrastructure or network paths must be verified separately in production.

| Question | What we found locally | What to check separately in production |
| --- | --- | --- |
| How many search results remain? | 3 for “切り口” (cut edge), 1 for “棚” (shelf), 0 for “てん” (the reading *ten*) | The same text gives the same results. Test again when you edit the definitions |
| Do audio and video play? | Both played from beginning to end in Chrome | Seeking and playing video in Safari |
| Can we request part of a file (Range)? | `hermet dev` returned the whole file with `200` | Use the same `curl` command to see if the production URL behaves the same way |
| What can we read if we lose the connection? | Six pages, the picture, and search worked. Audio and video didn’t, even after we’d played them | Follow the same steps from the first visit at the production URL |
| How long until something appears? | First content appeared in 44 to 76 milliseconds on the same computer | Values on other devices and connections from farther away |

Local and production environments differ in both file serving and network routes to the browser. Separating what was verified locally makes post-deployment checks explicit.

### Check your understanding

1. You entered `てん` and got zero results. Can you conclude that the page for 天 hasn’t been made?
2. We added “From 天 to 地” to the list and the four individual pages. Which of those six pages can’t we build until we have an actual search term?
3. You could see both the picture and the video with the server running. When you stop it, you still see the picture, but the video won’t play. What do you check first?
4. On one try the response was complete at 16 milliseconds and the first content appeared at 52 milliseconds. How long was it from the start of opening the page to the first content appearing?
5. Of the four words, you want to add a line that isn’t in the print dictionary just to the entry for 地. If you want that same sentence on the list too, where in the text we prepared would you make the change?

### Answers and explanations

1. No. The search field inspects only the definition paragraph inside each `li`, so it does not match readings such as `てん`. To browse by reading, clear the input and select the “天（てん）” link.
2. All six pages can be built in advance. A search term is needed only in the browser to decide which definitions already on the list to hide.
3. Check whether the video file is included in the offline precache. This version of Hermet precaches the guide page and its `<img>` diagram, but excludes audio and video contents. Playing them while online does not change this: the Service Worker does not cache responses beyond the initial set and passes Range playback requests straight through to the network, so this version of Hermet’s Service Worker alone cannot support offline video playback.
4. 52 ms. Both timestamps are measured from the same navigation start, so they are not added together. This figure alone does not confirm whether the entire definition of 天 was readable at that moment.
5. Edit the `body` field of the entry with `id` `bottom` inside the `words` function in `src/pages/words.rs`, then rebuild and verify the updated text on both the list page and the individual entry page.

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
| 36-4 | Api::get(shared(...)) | A registration that can also serve an R2 file to everyone alike. Honors Range (first seen in Chapter 22) |
| 36-5 | navigator.serviceWorker.ready | Lets us wait for a Service Worker for the current page to become active |
| 36-5 | Network-First | Try the network first and look for the saved copy if that fails |
| 36-6 | performance | Access to records such as timings measured by the browser |
| 36-6 | getEntriesByType | A method for collecting records by type |
| 36-6 | responseEnd | Here, the point when the browser finished receiving the response for the page |
| 36-6 | getEntriesByName | A method for collecting records by name |
| 36-6 | first-contentful-paint | The name of the record for when the browser first drew content such as text or an image on the screen |

### On to the next chapter

In this chapter, search results such as 3 matches for “切り口” and 1 match for “棚” were verified by typing terms and counting manually. Instead of repeating manual checks after every text edit, you can write inputs and expected outputs in code and verify them automatically.

Edge cases such as display behavior when a member number grows from one digit to two digits can be verified the same way. Next, Chapter 37 introduces testing and debugging by verifying inputs and expected outputs on short functions.

Next up — Chapter 37 — Testing and debugging
