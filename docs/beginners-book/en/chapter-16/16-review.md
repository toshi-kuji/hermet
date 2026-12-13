## Chapter 16 review — “I’m pretty sure it had the word Rust…”

“Is this the book?” The customer nods at the copy of *Rust for Beginners* Aki holds out. Now we can have the same exchange on the Hidamari Books page. Someone who’s forgotten a title needs to type just a little of what they remember.

### Where one word went

We made `bookshop/search`. Let’s recall three files in that project in the order a search term passed through them. Suppose the customer remembered `入門` (“introduction”) in the title.

| Where | What we did |
|---|---|
| `src/components/search.html` | Read `入門`, put it in the URL as a condition, and asked with GET |
| `src/manifest.rs` | Connected `/api/books` to the function to call |
| `src/pages/books.rs` | Read `入門` from `q`, compared it with book titles, and returned the matching titles we’d collected |
| `src/components/search.html` | Read and checked the JSON and made a line for `Cloudflare入門` (*Introduction to Cloudflare*) |

The same file appears at the beginning and end of the table. In between, the customer might already have started typing “Rust.” Even if the title that comes back is correct, it might no longer be the title we want on the screen.

### Check your understanding

1. We’re searching for `Rust&CSS` as one unbroken term. What’s the trouble with writing `?q=Rust&CSS` as it stands? How does our component send it?
2. When we searched for `海` (“sea”), no books appeared in the list. The list is also empty when we click Search with just spaces in the field. How do the two cases differ in the requests that reached the server?
3. Aki added a book, and we could read the `<b>` in its title literally. Which line made that possible?
4. A customer searches for `入門` and immediately searches again for `Rust`. After *Rust for Beginners* appears, communication for the earlier `入門` request breaks off. What should we leave on the screen? Where do we decide?
5. The response indicated success and we could read the text as valid JSON. But the contents were `{"titles":"入門"}`. Since there are two characters, can we display a count of two search results?
6. We opened `/api/books?q=Rust` twice in a row. Did the second response come from a saved copy like the pages in Chapter 10?

### Answers and explanations

1. We also use `&` to separate conditions. We pass only the part we want as a value to `encodeURIComponent` and send `?q=Rust%26CSS`. On the server, `query.get("q")` lets us read the word with an `&` in the middle.
2. We made a request for `海` and got `{"titles":[]}` in a successful response. With spaces alone, the finished component asks us to enter something and makes no request in the first place. If an empty condition reaches the endpoint directly, it’ll turn the request down there too.
3. It’s `item.textContent = title;`. Whatever symbols are in the title, this line puts them in as text. We made the surrounding `li` separately with `document.createElement("li")`.
4. Keep *Rust for Beginners*. Even in the `catch` we enter when communication breaks off, we compare the `mine` we saved with the current `turn`. With an outdated number, we don’t even show an error message.
5. Here we’ll display “Unexpected response format.” That’s because `titles` holds one string. We agreed that even a single book should go in an array, as in `{"titles":["入門"]}`. After reading the JSON, we still have to check the agreement with the other end.
6. We didn’t get a saved copy. An endpoint registered with `Api::get` answers entirely at the Gate without going through the Renderer, so it stays out of the shared cache. The response always includes `Cache-Control: private, no-store` and every request calls `search`.

### Key terms

| First seen | Term | What to remember |
|---|---|---|
| 16-1 | Web API | An interface for asking another program to do work over HTTP |
| 16-2 | JSON | A format for exchanging strings, numbers, lists of values, and more as text following set rules |
| 16-2 | JSON array | Values in order inside square brackets |
| 16-2 | JSON object | A collection of name and value pairs inside braces |
| 16-2 | Key | The name given to a value in a JSON object |
| 16-2 | Property | An item on a JavaScript object that we can read by name |
| 16-3 | Serialization | Writing program values out in a form we can exchange or store |
| 16-3 | Serde | A crate for writing Rust values to other formats and reading them back |
| 16-3 | Dependency | Another package we use to build our program |
| 16-3 | Feature | A capability a crate provides that we can enable as needed |
| 16-3 | Serialize | A contract for telling Serde how to write out a value |
| 16-3 | Rust attribute | An instruction between `#[` and `]` that applies to the item just below it |
| 16-3 | derive | Asks for code for a specified job based on the shape of a struct or other type |
| 16-4 | Query | A Hermet type for reading conditions at the end of a URL by name |
| 16-4 | Api::get | Connects GET at a specified path to a function that returns data |
| 16-5 | Query string | The part after the question mark in a URL for conditions and other details |
| 16-5 | Query parameter | A name and value pair in a query string |
| 16-5 | Percent-encoding | Represents character data in a URL with a percent sign followed by two characters chosen from `0`–`9`, `A`–`F`, or `a`–`f` |
| 16-5 | encodeURIComponent | A JavaScript function that converts the necessary characters to put a value into part of a URL |
| 16-6 | fetch | Sends a request from the browser to a specified URL |
| 16-6 | await | Waits for the result before continuing |
| 16-6 | response.ok | Indicates whether the response’s status code falls in the success range |
| 16-6 | response.json() | A method call that reads the response body as JSON and turns it into a JavaScript value |
| 16-6 | try and catch | A pair for saying what to do instead if an error interrupts the work |
| 16-7 | document.createElement | Creates a new element given a tag name |
| 16-7 | XSS | A problem where an unintended script runs in a visitor’s browser |
| 16-7 | CSP | A response header telling the browser what to allow on the page |
| 16-8 | input event | Fires when someone changes what’s in a field, for example |

### On to the next chapter

Hinata tries entering `読書会` (“reading group”) in the search field. One line comes back, `No books matched “読書会”.` All this endpoint can tell us is whether the titles of two books contain that word. Nowhere does it say what time the reading group starts.

Remember Hinata’s question in Chapter 15 about the time of the reading group? Our practice form went as far as checking the question we received and pointing the browser to a thank-you page. Not one message has reached Aki yet.

And the rule for the GET endpoint we just made was to do only work that reads. The `GetDeps` that `search` received has no tools for sending email either. Where should we deliver the customer’s question from, and what could we use to get it to Aki to read after closing time?

Next up — Chapter 17 — Sending email
