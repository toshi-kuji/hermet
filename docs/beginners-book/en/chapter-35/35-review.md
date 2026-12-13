## Chapter 35 review — A page makes its way from a notebook to readers

Search for “しおり” (bookmark) in Work Notes and we can now find one procedure. When you change the banner at the entrance and don’t see what you expected, check both the value you wrote and the screen you got back. Nobody needs to wait for Aki to come to the store to find that out anymore. The page we couldn’t find even by leafing through the notebook is now somewhere the Saturday helper and the weekday evening helper can both search with the same word.

On the way to reaching the staff, who could read this page changed a little at a time. Let’s line up where we checked by who was looking.

### Where did it appear in each of the three windows?

| When | Reader’s search | Contributor’s record | Editor’s review queue |
| --- | --- | --- | --- |
| Before writing | Zero matches for “しおり” | No such post | No such post |
| When asked to fix the tags | Zero | Still unsaved | No such post |
| On submission | Zero | `submitted`, article location blank | Aki’s title is there. |
| On fetching again after approval | One | `published`, article location filled in | Aki’s title is gone. |

Just hearing “I can’t find it” doesn’t narrow the search down to one place. Readers search `articles`, while contributors and editors look at `posts`. Contributors pick out their own writing. Editors select what’s waiting for review regardless of who wrote it.

If the editor says “It hasn’t arrived,” first ask the writer if they got as far as “Sent for review.” On the other hand, when a post has disappeared from the editor’s queue but the list the reader sees is old, check both the articles table and the cache of the HTML we delivered. Just what we wanted to record in our first contribution to Work Notes.

### Find the places we changed

We put the heading for the Work Notes home page in `src/pages/home.html`. The seven we saw first in the reader’s window came from counting the rows we used in the list. With the new article from our post we got to eight.

Along the way we noticed that the person handling review couldn’t read the most important part, the body. Taking the existing summary field as a guide, we changed the whole path through the column we select from the table, the place we receive it in Rust, the handoff for display, and the HTML that builds the screen. There’s no need to deliver that same body to readers before the review is done. The important thing was adding it only to the page the editor receives.

### Check your understanding

1. There were three articles with the `cache` tag. Why did searching for the same word on the home page give us four?
2. We tried to read up to three articles even though we only show two per page. What display decision was that for? How many do we skip for the next page?
3. If a contributor can’t open `/review`, can we leave the role off `/review/approve` for approvals?
4. Why wouldn’t just adding `<pre>{body}</pre>` to the editor’s list make the body readable?
5. Why did we ask D1 to change the posts table and the published articles table together? Does a tab we already had open change at the same time?
6. When we opened the record of a post we saw two commas in a row, `submitted,,`. Which field is empty? When does it get filled in?
7. Even entering the same `aki` in another window didn’t get us the draft we submitted earlier. Does that mean that even on a well-designed membership site we can’t get our records back after signing in again?

### Answers and explanations

1. When we follow a tag we select articles matching the entire tag name. The search on the home page checks the body too. In the sample “Searching with a GET API,” the body had the sequence `cache` in the word `cached`.
2. It’s to decide whether to show “Next.” If we got as far as a third article, we have another page. We skip the two we already showed. The third article we read to check for more goes first on the next page.
3. We check for an editor at the point of accepting an approval too. Someone could open the page as an editor and then change roles in another tab of the same browser. The server decides based on the role of the person making the request now.
4. Even with the body in the table, we need to select the column, receive it in a Rust `Row`, and pass it to a field in `SubmittedRow` to deliver it to that spot in the HTML. We followed the path `summary` was already taking.
5. If just the published article or just the mark saying “Published” stayed behind, the record and what readers see would disagree. What we can change together is the data handled by that group of SQL statements. Clearing the page cache comes afterward, and reloading a tab that’s been open comes later still.
6. It’s the fourth field, `url`. Once the approved post gets a slug and is published, a newly fetched record includes the path to open the article. A file saved earlier stays as it was.
7. This sample took us in as a new contributor even with the same display name. With a way to verify members and use the previous member number once we’ve confirmed it’s the same person, we can read back records tied to that person. Our name-only sign-in here was for trying each person’s role locally.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 35-1 | Knowledge base | A collection of procedures and findings that people can search and read when they need them |
| 35-2 | Article tag | A short name attached to an article to indicate its topic |
| 35-2 | Slug | A short name used as part of a URL to identify a single item |
| 35-2 | &#124;&#124; | The SQL operator that joins the strings on either side |
| 35-2 | GLOB | SQLite syntax for matching a character pattern, distinguishing uppercase from lowercase |
| 35-3 | LIKE | SQL syntax for checking whether a string fits a specified pattern |
| 35-3 | `%` | A marker in LIKE matching any sequence of zero or more characters |
| 35-3 | ESCAPE | Specifies a marker for reading special characters in LIKE literally |
| 35-3 | OR | Selects cases where any of the listed conditions holds |
| 35-4 | ASC | Specifies sorting from the smallest value up |
| 35-4 | OFFSET | SQL syntax for specifying how many entries to skip from the beginning before reading |
| 35-4 | with query | Specifies the names to pass from the query string to a Server Island |
| 35-5 | submitted | In Work Notes, the value for a post waiting for an editor’s review |
| 35-7 | published | In Work Notes, the value for a post that’s already been published |
| 35-8 | Transaction | A group of operations we can commit or undo together |
| 35-8 | batch | Here, a method for passing prepared SQL statements to D1 together to run in order |
| 35-8 | INSERT INTO … SELECT | A way to write rows based on the rows we select |
| 35-8 | date('now') | SQLite syntax for getting the current date in UTC |
| 35-9 | not_found_ttl | Sets the cache lifetime in seconds for a “not found” response |
| 35-9 | purge_queue | Specifies the D1 database for keeping purge requests to retry later |
| 35-10 | zip | A method that takes one item at a time from each of two sequences in order and pairs them up |

### On to the next chapter

Several people wrote for Work Notes and an editor read each piece before publishing it. We didn’t know what articles would arrive until someone submitted them. So readers looked them up afterward using the tags on the articles and a search that went all the way into the body. Remember what happened at the store and you can type “しおり” to find the record of that day.

But someone looking for a word won’t always know how to write it. When you work with books, sometimes all you remember about a word you heard at the front of the store is how it sounded. You have a book right in front of you and you’d like to check which part someone meant, but you don’t know which characters to put in the search box.

In the next chapter we’ll build a small dictionary of just a few words that Aki collects, reads over, and then distributes. What should we write in the draft for each word so it makes sense both to someone who knows only the sound and to someone who opens just that word’s page?

Next up — Chapter 36 — Building a content-rich website
