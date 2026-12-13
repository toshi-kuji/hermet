## Chapter 22 review — Changing the color of the sunrise

Aki brings the sunrise picture over again. The red circle is a little bigger now so people can spot it farther away from the shelf. “We used the same cover on that booklet too, didn’t we?” Aki pauses to think.

We’ve already cleared away the practice row, but just for now let’s go back to when the first and fourth books used the same picture. Both have cards that say `shared/morning.png`.

### Change just one book

The booklet’s already been printed, so Aki wants to leave its cover alone. What would happen if we saved the new picture under `shared/morning.png` in this case? Both cards would point to the new picture together.

Give the newly drawn picture a different key, say `shared/morning-large.png`. Save it under that name first and check that you can read it back. Then change just `cover_key` in the first book’s row. Keep the old picture for the fourth book.

From the browser’s point of view the first book’s cover is still at `/covers/1`. Allow for the possibility that the browser will use a copy it’s already received from that location for a while. As we checked in 22-4, “a while” at this bookstore is at most 60 seconds. The purge from Chapter 20 can only clear away copies on the bookstore’s side. It won’t reach copies the browser has already received. For a picture that can’t wait those seconds, we’ll need a new location for the browser to open as well as a new key.

### Change all the books that use the same picture

What if the booklet’s going back to print too and Aki says, “Please switch all the books that use this picture to the new one”? One possibility is to save the new picture under the same key. We’d want to check which cards use that key first. The change might reach books we weren’t expecting.

Even with two books pointing to the same picture, the places the browser goes to get them are `/covers/1` and `/covers/4`. Someone who looked at the first book a while ago and someone seeing the booklet for the first time just now will have different copies on hand too. Keep being able to save just once separate from everyone’s screens changing at the same time.

### When someone asks for a change, start by pointing to one book

| Where to check | Change just the first book | Change all books with the same picture |
|---|---|---|
| New local picture | Check format, dimensions, size, and appearance | Make the same checks and confirm we may use it for the other books too |
| R2 | Store under a different key | Updating the contents of the same key is an option too |
| D1 | Change `cover_key` for the first book | No need to change rows if we use the same key |
| Paths to reopen | `/covers/1` and `/covers/4`, the one we wanted to leave alone | Path for each book number that uses the picture |

Either request gives us the same result as far as seeing the first book’s picture change. Compare the cover of one more book at the end and Aki can check too whether we’ve changed exactly the books intended.

### Check your understanding

1. Three picture keys appear in the list, but there are only two pictures on the sample page. Where did we specify two?
2. If we specify just the six letters `shared` instead of `shared/`, does `shared-old/morning.png` fall inside that range?
3. In this chapter’s experiment, `/covers/3` first gave us a 500 and after the fix a 404. What changed?
4. `file` says PNG and the size is 247 bytes too. How do you check whether it’s identical to the original file you stored?
5. If we delete one book row from D1, may we delete the picture under the key written in that row too?
6. We’d like to build the headings and covers in `/gallery` from the rows of `books` in D1 too. What would you use from which section, and what choice would you revisit about copies of the page?

### Answers and explanations

1. We put two `<img>` elements in `src/pages/gallery.html`. This page never looks at the R2 list to decide how many pictures to show. We still had two headings after adding the row for number 4 because we wrote the titles directly in this HTML too.
2. Yes. We can’t distinguish `shared/` from `shared-old/` until we compare the seventh character. Our setting this time specifies seven characters including the final slash.
3. When the function chose a proof outside the declaration, Hermet stopped before serving it and returned a 500. Once we removed the line we’d added, the function answered that it had no picture to give for that number, so we got a 404. We never changed the contents of the bucket.
4. Use `cmp` to compare what you retrieved locally with the file you used when storing it. A different picture could have the same type and size.
5. That row alone can’t tell you. First check whether other books use the same key and whether there’s anywhere else that needs the picture.
6. As with the list in 18-8, use `shared.all` to read the rows of `books` together and `Markup::each` to join the `<h2>` and `<img>` pairs for each book. Build `src` in `<img>` from the row’s `id` to get something like `/covers/1`. There’s no need to write `cover_key` into the HTML. Picking the key is still the job of the function for `/covers/{id}`. Our current `/gallery` uses `.until_deploy()`, so left as it is, the old list would stay until the next deployment even after we added a row. Reconsider whether to put an expiration time on the copy or use a purge from Chapter 20 after adding a row.

### Key terms

| First seen | Term | Memory aid |
|---|---|---|
| 22-1 | `Cloudflare R2` | Service for storing files such as images by name and retrieving them by that name |
| 22-1 | `PNG` | One file format for recording images made up of tiny dots of color |
| 22-1 | Base64 | Way to represent the contents of files and other data using letters, digits, and a few symbols |
| 22-1 | `base64` | Command that turns contents into a Base64 string or restores the original |
| 22-1 | `--decode` | Option that tells `base64` to restore the original from the string |
| 22-1 | `>` | Writes what a command would have put on the screen to the file named on its right |
| 22-2 | Bucket | Container for grouping files we want to handle together in R2 |
| 22-2 | Object | Each individual file we put in an R2 bucket |
| 22-2 | Prefix | Common part at the beginning of a string of characters |
| 22-2 | `hermet dev r2` | Command for working with R2 on a site running locally |
| 22-2 | `list` (R2) | Get the objects currently in a bucket, listed in the order of the characters in the keys |
| 22-3 | `--path` | Specify which file to read for the contents we want to store |
| 22-3 | `--content-type` | Keep the type of what we store as a label alongside it |
| 22-3 | `image/png` | Name for a PNG image |
| 22-3 | Byte | Unit for measuring the amount of data in a file |
| 22-3 | `etag` | Mark that helps us tell stored contents apart |
| 22-3 | `uploaded` | Time we stored an object, in milliseconds since January 1, 1970 |
| 22-3 | `--prefix` | Narrow a list to keys starting with the specified characters |
| 22-4 | `images` | Setting for where we want to allow images to load from |
| 22-4 | `img-src` | Part of CSP specifying where the browser may load images from |
| 22-4 | `File` | Type telling Hermet which file we want to return to the person asking |
| 22-4 | `File::r2` | Function bringing together the type, bucket, and key for serving an R2 file |
| 22-4 | `FileKind` | Type representing the kinds of files Hermet can deliver |
| 22-4 | `shared_r2` | Method deciding which part of R2 we may read for public distribution |
| 22-4 | `download` | Method registering an endpoint for delivering things like files |
| 22-4 | `Download::public_file` | Pairs a path returning the same file to anyone with the function that selects it |
| 22-6 | `file` | Command that checks file type from features of the contents independently of the name |
| 22-6 | `--mime-type` | Option to show the result from `file` as a short name like `image/png` |
| 22-6 | `text/plain` | Name for plain text |
| 22-6 | `Content-Type` | Header telling the recipient what kind of data to read the body as |
| 22-6 | Image pixel | One of the tiny dots making up a picture |
| 22-6 | `wc` | Command counting things such as lines and words in a file. Use `-c` to count bytes |
| 22-6 | `cmp` | Command comparing two files byte by byte from the beginning and reporting where they first differ |

### On to the next chapter

Aki entered the pairs of book numbers and covers locally. It’s a job where you can check which picture to use one at a time. But there are numbers at the bookstore that Aki can’t decide alone.

How many new books are due in tomorrow? Come morning, the person in charge of the new releases shelf gets in touch with Aki. “Report 31, 12 books.” Next let’s save Aki the job of copying out that message every morning.

Next up — Chapter 23 — Running tasks on a schedule
