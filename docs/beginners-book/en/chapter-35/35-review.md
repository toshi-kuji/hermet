## Chapter 35 review — A page makes its way from a notebook to readers

Searching “しおり” (bookmark) in Hidamari Books’ Work Notes now immediately surfaces the procedure for verifying both database values and screen output after a banner update. Knowledge that was buried in a paper notebook is now a searchable knowledge base accessible to both Saturday and weekday evening staff.

### State visibility across the three roles (reader, contributor, editor)

The table below tracks a single submission’s visibility across all three roles:

| Stage | Reader search (`articles`) | Contributor CSV (`posts`) | Editor review queue (`posts`) |
| --- | --- | --- | --- |
| Before writing | 0 matches for “しおり” | No row | No row |
| Tag validation error (422) | 0 matches | Not saved | No row |
| After submission (303) | 0 matches | `submitted`, `url` blank | Listed in pending queue |
| After approval & reload | 1 match | `published`, public `url` populated | Removed from pending queue |

When investigating “I can’t find an article,” separate the target table and role: readers query `articles`, while contributors (filtered by `author`) and editors (filtered by `status = 'submitted'`) query `posts`. If a post is missing from `/review`, verify the contributor reached `/posts/saved`; if an approved post is missing from the reader’s list, check both `articles` and the HTML cache.

### Summary of code changes made in this chapter

- **Home page (`src/pages/home.html`)**: Customized the heading and published count text for Hidamari Books. The count (7 → 8) is computed directly from `articles::all`.
- **Review body rendering (`src/components/review.rs`, `src/components/review/submitted.html`)**: Following `summary`, added `body` to `Row`, the `SELECT` query, `SubmittedRow`, and `<pre>{body}</pre>`. Public pages were untouched, restricting draft body visibility to the editor-only Server Island.

### Check your understanding

1. Three articles carried the `cache` tag, yet searching `cache` on the home page returned four. Why?
2. Each tag page displays only two articles, yet `LIMIT` requested `PAGE_SIZE + 1` (3). What decision does that third row support, and what `OFFSET` is used for page 2?
3. If contributors cannot open `/review`, is it safe to omit `.only_for([EDITOR])` from the approval endpoint `/review/approve`?
4. Why does adding `<pre>{body}</pre>` to `submitted.html` alone fail to display the body?
5. Why are inserting into `articles` and updating `posts` grouped inside D1’s `db.batch`? Does committing the batch immediately update an already-open reader tab?
6. In the pre-approval CSV, `submitted,,` had two consecutive commas. Which column is empty, and when is it populated?
7. Logging in as `aki` in another window returned a header-only CSV. Does that mean real membership sites lose a user’s records when they log in again?

### Answers and explanations

1. Tag lists match exact tag names via `(',' || tags || ',') GLOB '*,cache,*'`, whereas search runs `LIKE '%cache%'` across `title`, `summary`, `body`, and `tags`—matching `cached` in the body of “Searching with a GET API.”
2. To determine whether to render a “Next” link in a single query. Receiving a third row sets `more = true` before truncating to two rows. Page 2 uses `OFFSET 2` (the two rows already shown).
3. No. A user could open `/review` as an editor and switch roles in another tab before submitting; the server must enforce `EDITOR` on the `POST` handler itself.
4. `body` must also be selected in the SQL query, deserialized into `Row`, and mapped into `SubmittedRow` before the template can render it.
5. Without atomicity, a partial failure would leave `posts` and `articles` inconsistent. `db.batch` only covers those D1 writes; cache purging runs afterward, and already-open browser tabs only update when reloaded.
6. The fourth column, `url`. Once approved and assigned a slug (`published`), a newly downloaded CSV includes `/articles/{slug}` (previously saved files are not modified).
7. This sample’s local login generates a fresh internal user ID on every login and filters CSV rows by `session.user.id` rather than display name. Production sites verify identity and map returning users back to their original user ID.

### Key terms

| First seen | Term | Summary |
|---|---|---|
| 35-1 | Knowledge base | A searchable collection of operating procedures and troubleshooting notes |
| 35-2 | Article tag | A short topic identifier assigned to an article |
| 35-2 | Slug | A short URL-safe identifier that uniquely names one article |
| 35-2 | &#124;&#124; | SQL string concatenation operator |
| 35-2 | GLOB | SQLite case-sensitive pattern-matching operator |
| 35-3 | LIKE | SQL wildcard substring-matching operator |
| 35-3 | `%` | `LIKE` wildcard matching zero or more arbitrary characters |
| 35-3 | ESCAPE | Clause defining an escape character for literal wildcards in `LIKE` |
| 35-3 | OR | Logical operator satisfied when any listed condition is true |
| 35-4 | ASC | `ORDER BY` modifier for ascending order |
| 35-4 | OFFSET | SQL clause specifying how many leading rows to skip |
| 35-4 | with query | Hermet declaration forwarding URL query parameters to a Server Island |
| 35-5 | submitted | `posts.status` value indicating a post awaiting editorial review |
| 35-7 | published | `posts.status` value indicating an approved, published post |
| 35-8 | Transaction | A group of database operations committed or rolled back atomically |
| 35-8 | batch | D1 method executing prepared SQL statements sequentially in one transaction |
| 35-8 | INSERT INTO … SELECT | SQL statement inserting rows derived from a `SELECT` query |
| 35-8 | date('now') | SQLite function returning the current UTC date |
| 35-9 | not_found_ttl | Cache lifetime in seconds for 404 responses |
| 35-9 | purge_queue | D1 binding storing failed purge requests for scheduled retries |
| 35-10 | logged_in | How an API’s path says that any logged-in member may call it, whatever the role |
| 35-10 | zip | Iterator method pairing elements 1-to-1 from two sequences |

### On to the next chapter

The knowledge base in this chapter is a dynamic database-backed site where multiple contributors submit posts and readers search live data. By contrast, curated reference content—such as a bookstore glossary where readers may know only how a term sounds or need reliable offline access—fits static site generation with client-side search and offline support.

In the next chapter, we build Hidamari Books’ glossary (a content-centric static site) using Markdown-based static generation, a build-time search index, and offline reading via a Service Worker.

Next up — Chapter 36 — Building a content-rich website
