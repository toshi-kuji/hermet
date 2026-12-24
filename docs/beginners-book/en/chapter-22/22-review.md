## Chapter 22 review — Changing the color of the sunrise

Aki brings a revised sunrise cover with a larger red circle so customers can spot it more easily. Imagine we are back in the state where both book `1` and booklet `4` point to `shared/morning.png`. Below we compare the procedures for updating only one book versus updating all books sharing that cover key.

### Replacing the cover for one book only

To update book `1` without changing booklet `4`, store the revised image under a **new R2 key** (such as `shared/morning-large.png`):

1. Upload the new image to `shared/morning-large.png` in R2 and verify it is readable.
2. Update `cover_key` in D1 for book `1` only (keep `shared/morning.png` intact for book `4`).

Because book `1` is still served at `/covers/1`, existing browser caches remain valid for up to 60 seconds (`Cache::Ttl(60)` from 22-4). Purges clear only server-side caches; if an image cannot wait 60 seconds, assign a new delivery URL as well as a new key.

### Replacing the cover for all books sharing the key

When all books using that artwork should switch to the new image, overwriting the existing key (`shared/morning.png`) is an option:

- **Check references first**: Query D1 for every row referencing `shared/morning.png` before overwriting so no unintended book changes.
- **Account for staggered cache expiry**: Even though R2 is updated once, browsers request `/covers/1` and `/covers/4` separately, so visitors will not see the change simultaneously across all screens.

### Comparing the two replacement strategies

| Check / step | Replace book 1 only | Replace all books using the key |
|---|---|---|
| New local image | Verify format, dimensions, size, and appearance | Same checks plus confirm approval for all referenced books |
| R2 | Upload under a new key (`shared/morning-large.png`) | Overwriting `shared/morning.png` is also an option |
| D1 | Update `cover_key` for book 1 | No row updates required if reusing the key |
| URLs to verify | `/covers/1` and unchanged `/covers/4` | `/covers/{id}` for every referencing book |

Checking both the updated book and an unaffected book (`/covers/4`) confirms the change affected the exact intended scope.

### Check your understanding

1. Three keys appear in R2 `list`, yet `/gallery` shows only two covers. Where is that count of two defined?
2. If `.shared_r2` specifies the six characters `shared` instead of `shared/`, does `shared-old/morning.png` fall inside the allowed scope?
3. In this chapter’s experiment, `/covers/3` first returned `500` and later returned `404`. What changed?
4. `file` reports PNG and `wc -c` reports 247 bytes. How do you verify the retrieved file is byte-for-byte identical to the original?
5. When deleting a row from `books` in D1, can you immediately delete the R2 object referenced by its `cover_key`?
6. To generate `/gallery` headings and covers dynamically from D1 `books`, which section’s tools do you use, and what cache setting must you reconsider?

### Answers and explanations

1. `src/pages/gallery.html` hardcodes two `<img>` elements. `/gallery` does not read R2’s object list, which is also why inserting row `4` in D1 left `/gallery` with two headings.
2. Yes. Prefix matching cannot distinguish `shared/` from `shared-old/` until the seventh character, which is why `.shared_r2` includes the trailing slash (`"shared/"`).
3. Before the fix, the handler returned `draft/test.png` (outside `.shared_r2`), causing Hermet to abort with `500` before reading R2. After removing that branch, the handler returned `Ok(None)`, producing `404` (the bucket contents did not change).
4. Compare the downloaded file against the original source file using `cmp`, because different images can share the same format and byte count.
5. Not without checking first. Verify that no other book rows or features reference the same R2 key before deleting the object.
6. As in 18-8, fetch all rows with `ctx.shared().all` and render each book’s `<h2>` and `<img src="/covers/{id}">` with `Markup::each` (`cover_key` does not need to appear in HTML). Because `.until_deploy()` would keep serving the old list until the next deployment, switch to a TTL cache or purge on update (Chapter 20).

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
| 22-3 | `--content-type` | Keep the type of what we store as metadata alongside it |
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
| 22-4 | `Api::get(shared(...))` | Pairs a path returning the same file to anyone with the function that selects it |
| 22-4 | `context::SharedApiGet` | Type of the context received by the handler of an API that gives everyone the same answer |
| 22-6 | `file` | Command that checks file type from features of the contents independently of the name |
| 22-6 | `--mime-type` | Option to show the result from `file` as a short name like `image/png` |
| 22-6 | `text/plain` | Name for plain text |
| 22-6 | `Content-Type` | Header telling the recipient what kind of data to read the body as |
| 22-6 | Image pixel | One of the tiny dots making up a picture |
| 22-6 | `wc` | Command counting things such as lines and words in a file. Use `-c` to count bytes |
| 22-6 | `cmp` | Command comparing two files byte by byte from the beginning and reporting where they first differ |

### On to the next chapter

In this chapter, we managed and served binary cover files by combining CLI uploads with D1 and R2. In Chapter 23, we automate recurring data imports—such as daily new-release shipment reports (“Report 31, 12 books”)—by implementing **scheduled tasks (Cron Triggers)**.

Next up — Chapter 23 — Running tasks on a schedule
