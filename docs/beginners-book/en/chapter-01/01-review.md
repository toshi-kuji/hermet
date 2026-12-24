## Chapter 1 review — Back at Hidamari Books

Your friend reports back: "I had to wait a bit for the cover, but I found the book. When I opened the page again at home, though, the quantity I’d picked had reset." The first question to ask is: "Did you press 'Add to cart' after picking the quantity?" Even when both screens show `2` before closing, whether that value persists depends on whether it lived only in the browser or was saved on the server.

### Check your understanding

Answers and explanations follow immediately below. Use the key terms tables at the end to jump back to where any term was introduced.

1. After opening book 1, a user opens book 2 at the same store. Which part of the URL resolves where to connect, and which part changes to request a different book?
2. The heading renders, but the cover image is missing. The Network panel shows `200` for the product page and `404` for the image. Did communication with the store fail? What should you check first?
3. You edited the displayed price to ¥1 in DevTools. Should the server use a price sent by the browser to compute the cart total? What else must the server do?
4. Compare mistyping a template placeholder name with storing another book’s title in the correct field. Which error can Rust catch, and why?
5. Two visitors open the store sequentially and the second receives the cover immediately. Was the Rust program recompiled for the second visitor? What might have been reused?
6. For Hidamari Books, which component handles each of the following: the book description, the member name in the greeting, and the selected quantity before clicking "Add to cart"?

### Answers and explanations

#### 1. Hostname vs. path in a URL

The hostname (`hidamari.example`) used to resolve the destination stays unchanged. Only the path changes from `/books/1` to `/books/2`. DNS never looks up book IDs.

#### 2. Interpreting `200` vs. `404`

Both requests succeeded in communicating with the server and received HTTP responses. The product page HTML returned `200`, while the image returned `404` (not found at the requested path). Compare the requested image URL against the actual folder path and filename.

#### 3. Server-side price lookup and validation

Never trust a price sent from the browser. The server looks up the authoritative unit price in its own database using the book ID, checks stock availability, and validates the quantity. Editing the DOM in DevTools never modifies server records.

#### 4. Structural/type checks vs. data accuracy

If the struct field is `title` and the template requests `titel`, `hermet check --full` fails during Rust compilation with a missing-field error. By contrast, both "Rust for Beginners" and "Introduction to Cloudflare" are valid `String` values, so verifying that book 1 shows the right title requires checking the database data and rendered output.

#### 5. Pre-compiled Wasm and edge caching

The Rust program is compiled to Wasm ahead of time before deployment; it is never recompiled per visitor. For the cover image, a valid edge cache entry at the same edge location can serve the second visitor directly—though a fast response alone does not prove a cache hit occurred.

#### 6. Applying the three questions

Apply the three questions from Section 1-8:

- **Book description (Sharing: yes)**: Identical for all users, so the Shared Renderer includes it in shared HTML.
- **Member name in greeting (Personalization: yes)**: Varies per user, so the Gate renders it per request in a Server Island.
- **Selected quantity before adding to cart (In the browser: yes)**: Temporary browser-local state, so a Client Island manages it.

If you later append "By an author you bought before" to the description, that line depends on the logged-in user’s history and can no longer live in shared HTML. Placement depends on what data is required to generate the content, not where it sits visually.

### Key terms

#### Opening a page and using it

| First seen | Term | Summary |
|---|---|---|
| 1-1 | Browser | Software that retrieves web resources and renders pages |
| 1-1 | URL | String identifying the location of a page, image, or other web resource |
| 1-1 | Server | Computer or program that receives requests and returns responses |
| 1-1 | Scheme | Leading part of a URL indicating how to retrieve the resource (`https`, `file`, etc.) |
| 1-1 | Hostname | Name identifying the target server |
| 1-1 | Path | Part of a URL specifying which page or resource to request |
| 1-1 | IP address | Numeric address identifying a network destination |
| 1-1 | DNS | System that resolves hostnames to IP addresses |
| 1-1 | HTTP | Protocol governing browser-server requests and responses |
| 1-1 | Request | Message sent from a browser (or client) to a server |
| 1-1 | Response | Reply returned from a server to a browser |
| 1-1 | Status code | Three-digit code indicating the outcome of an HTTP request (`200`, `404`, etc.) |
| 1-2 | Input value | Value supplied or selected by a user and passed to a program |
| 1-2 | Input validation | Verifying that an input value satisfies required constraints |
| 1-2 | Logging in | Verifying identity to access user-specific data such as a personal cart |
| 1-3 | CSS | Language controlling visual styling and layout of HTML elements |
| 1-3 | JavaScript | Programming language executed in browsers (and server runtimes) |
| 1-3 | DOM | Interface allowing programs to read and modify the browser's in-memory document |
| 1-3 | Front end | User-facing layer handling display and interaction |
| 1-3 | Database | System for storing, querying, and updating structured data |
| 1-3 | Back end | Server-side layer handling requests, validation, and data management |
| 1-3 | Template | Reusable HTML blueprint containing placeholders for variable values |
| 1-3 | Server-side rendering (SSR) | Generating HTML on the server in response to incoming requests |

#### Getting ready to make a page in Rust

| First seen | Term | Summary |
|---|---|---|
| 1-4 | Hermet | Rust web framework for building sites that run on Cloudflare Workers |
| 1-4 | Rust | Programming language featuring strict compile-time type checking and high performance |
| 1-4 | String of characters | Sequence of characters such as a book title |
| 1-4 | Type | Classification defining what kind of data a value holds and what operations are allowed |
| 1-4 | `String` | Standard Rust type for strings |
| 1-4 | Struct | Custom type grouping named items (`struct`) |
| 1-4 | Field | Individual named item inside a struct |
| 1-4 | Build | Process of verifying and transforming source code into runnable artifacts |

#### Where things run and what you can reuse

| First seen | Term | Summary |
|---|---|---|
| 1-5 | Latency | Delay incurred as data travels across a network |
| 1-5 | Cache | System (or stored copy) that holds data temporarily for reuse |
| 1-5 | CDN | Globally distributed network delivering content from locations near users |
| 1-5 | Edge | CDN location that handles requests close to users |
| 1-5 | Cloudflare | Cloud provider operating a global edge network and web services |
| 1-5 | Origin | Source server where a CDN fetches original content |
| 1-5 | Edge cache | Cached copy stored at a CDN edge location |
| 1-6 | Cloudflare Workers | Service for running developer-written programs on Cloudflare's edge |
| 1-6 | Worker | Individual program deployed to Cloudflare Workers |
| 1-6 | Cloud | Using provider-managed compute and storage over the internet |
| 1-6 | Local environment | Setup on your own computer for writing and testing code |
| 1-6 | Deployment | Uploading built artifacts to the target environment and making them live |
| 1-7 | Source code | Human-readable program text written in a programming language |
| 1-7 | Compiling | Translating source code into target-specific instructions |
| 1-7 | Compiler | Tool that performs compilation |
| 1-7 | Target | Destination platform or format specified during compilation |
| 1-7 | WebAssembly (Wasm) | Standard portable binary instruction format supported across environments |

#### Who gets what?

| First seen | Term | Summary |
|---|---|---|
| 1-8 | Web framework | Tool providing architecture and common capabilities for web applications |
| 1-8 | Gate | Hermet entry point that receives every request handled by the Worker and handles user identification |
| 1-8 | Shared Renderer | Hermet role that generates shared HTML without access to user identity |
| 1-8 | Server Island | Component rendered in the Gate per request for user-specific HTML |
| 1-8 | Streaming | Sending response chunks incrementally as they become ready |
| 1-8 | Client Island | Component using browser JavaScript to handle local UI interactions |
| 1-9 | Web app | Website that performs work dynamically in response to user actions |

### On to the next chapter

In Chapter 2, you will set up the local development environment for Hidamari Books, starting with basic terminal navigation and confirming your working directory.

Next up — Chapter 2 — Setting up your development environment
