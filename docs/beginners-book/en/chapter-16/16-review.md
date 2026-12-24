## Chapter 16 review — “I’m pretty sure it had the word Rust…”

“Is this the book?” The customer nods at the copy of *Rust for Beginners* Aki holds out. In this chapter, you implemented that counter exchange as a web API and Client Island in `bookshop/search`.

### File-by-file trace of a search keyword

Searching for `入門` (“introduction”) flows through three files as follows:

| Where | What we did |
|---|---|
| `src/components/search.html` | Read `入門`, encoded it into a query parameter with `encodeURIComponent`, and sent a GET request via `fetch` |
| `src/manifest.rs` | Bound `/api/books` to the `books::search` handler |
| `src/pages/books.rs` | Read `q` from `Query`, filtered titles case-insensitively, and returned the matching titles as JSON |
| `src/components/search.html` | Parsed and validated the JSON, then safely created an `<li>` element displaying `Cloudflare入門` |

If the user edits the input or starts another search while a request is in flight, sequence numbers (`turn` and `mine`) discard stale responses before they touch the UI.

### Check your understanding

1. What goes wrong if you send `Rust&CSS` verbatim as `?q=Rust&CSS`, and how does the finished component send it?
2. Both searching for `海` (“sea”) and submitting spaces leave the results list empty. How do the requests reaching the server differ?
3. Which line ensures that `<b>` inside a book title renders as literal text rather than an HTML tag?
4. A user searches for `入門`, immediately searches for `Rust`, sees *Rust for Beginners*, and then the earlier `入門` request fails with a network error. What stays on screen, and where is that decided?
5. If the server returns HTTP 200 with valid JSON `{"titles":"入門"}`, should the UI display “2 found” because the string has two characters?
6. If you open `/api/books?q=Rust` twice in a row, does the second response come from the Shared Renderer cache as in Chapter 10?

### Answers and explanations

1. `&` is parsed as a query parameter separator, truncating `q` to `Rust`. Apply `encodeURIComponent` to the value only to send `?q=Rust%26CSS`, so `query.get("q")` receives `Rust&CSS`.
2. Searching for `海` sends `GET /api/books?q=...` and receives HTTP 200 with `{"titles":[]}`. Submitting spaces is stopped by client-side `trim()` validation and sends no request (direct requests with empty `q` are also rejected with HTTP 400 on the server).
3. `item.textContent = title;`. Creating `<li>` with `document.createElement("li")` and assigning the title to `textContent` guarantees plain-text rendering.
4. *Rust for Beginners* stays on screen. Checking `if (mine !== turn) return;` inside `catch` suppresses even error messages from outdated requests.
5. No. `Array.isArray(reply.titles)` returns `false`, so the UI displays `"Unexpected response format."` Even a single result must follow the array contract `{"titles":["入門"]}`.
6. No. Endpoints registered by passing the path directly to `Api::get`, as in this chapter, respond directly at the Gate without passing through the Shared Renderer, so they are never stored in the Shared Renderer cache. Responses include `Cache-Control: private, no-store` and invoke `search` on every request.

### Key terms

| First seen | Term | What to remember |
|---|---|---|
| 16-1 | Web API | An HTTP interface for requesting work from another program |
| 16-2 | JSON | A text format for exchanging strings, numbers, arrays, and objects |
| 16-2 | JSON array | Ordered values enclosed in square brackets `[]` |
| 16-2 | JSON object | Key-value pairs enclosed in curly braces `{}` |
| 16-2 | Key | The name paired with a value inside a JSON object |
| 16-2 | Property | A named entry on a JavaScript object |
| 16-3 | Serialization | Converting in-memory program values into a transmittable or storable format |
| 16-3 | Serde | A Rust crate for serializing and deserializing values across formats |
| 16-3 | Dependency | An external crate required to build or run a program |
| 16-3 | Feature | An optional capability a crate provides when enabled |
| 16-3 | Serialize | Serde’s trait defining how a value serializes itself |
| 16-3 | Rust attribute | Metadata in `#[...]` applied to the item immediately following it |
| 16-3 | derive | An attribute that auto-generates trait implementations from a struct definition |
| 16-4 | Query | Hermet type for reading URL query parameters by name |
| 16-4 | Api::get | Route builder binding a GET path to a JSON-returning handler |
| 16-5 | Query string | The portion of a URL after `?` carrying parameters |
| 16-5 | Query parameter | A `name=value` pair inside a query string |
| 16-5 | Percent-encoding | Encoding reserved or non-ASCII URL characters as `%` plus two hex digits (`0`–`9`, `A`–`F`, `a`–`f`) |
| 16-5 | encodeURIComponent | JavaScript function that percent-encodes a value for safe embedding in a URL |
| 16-6 | fetch | Browser function that sends an HTTP request and returns a response |
| 16-6 | await | Syntax that pauses an `async` function until an asynchronous operation settles |
| 16-6 | response.ok | Boolean property indicating a 200–299 HTTP status code |
| 16-6 | response.json() | Method that reads a response body and parses it as JSON |
| 16-6 | try and catch | Error-handling blocks for catching runtime exceptions |
| 16-7 | document.createElement | Method that creates a new HTML element by tag name |
| 16-7 | XSS | Vulnerability where injected content executes unintended scripts in a visitor’s browser |
| 16-7 | CSP | Response header restricting what scripts and operations the browser allows |
| 16-8 | input event | Event fired when a user modifies the value of an input field |

### On to the next chapter

The search endpoint built in this chapter does not change any data and searches only the static two-book list. Meanwhile, the contact form from Chapter 15 validates input and redirects to `/thanks` without actually delivering messages to Aki.

In the next chapter, you will connect form submissions to an external email delivery service to send real emails.

Next up — Chapter 17 — Sending email
