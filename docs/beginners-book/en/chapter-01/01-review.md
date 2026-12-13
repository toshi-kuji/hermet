## Chapter 1 review — Back at Hidamari Books

Your friend gets back to you about the book you recommended. “I had to wait a bit for the cover, but I found the book. The funny thing is, when I opened the page again at home, the quantity I’d picked was back where it started.”

What would you ask first? I’d ask, “After you picked the quantity, did you press ‘Add to cart’?” Two people might both see a 2 just before closing a page. What they see the next time they open it depends on where that number was remembered.

### Check your understanding

You’ll find the answers below. If a term is unfamiliar, the left column of the tables at the end points you back to the section where you first met it.

1. After the first book, your friend opens book 2 at the same store. Which part of the URL gives the name used to find where to connect? Which part changes to ask the store for a different book?
2. You can read the heading, but the cover is missing. The Network panel shows 200 for the product page and 404 for the image. Did communication with the store fail? Where would you look first?
3. You changed the price on your own screen to ¥1. Should the store use a price sent by the browser to calculate the total? What else does it need?
4. Compare misspelling the name of the field used in the heading with putting another book’s title into the right field. Which mistake can Rust catch, and why?
5. Two people visit the store and the second gets the cover right away. Did someone compile the Rust program again for the second visitor? What might the store have reused from the first visit?
6. Aki points to three things on the product page. There’s the description, the name in the greeting, and the quantity selected but still waiting to go into the cart. Where does Hidamari Books prepare each one?

### Answers and explanations

#### 1. Same store, different book

The hostname used to find the destination stays `hidamari.example`. Change the path from `/books/1` to `/books/2`. There’s no need to ask DNS about a book number.

#### 2. Which request got which reply?

Both requests got replies. The product page HTML arrived. The response for the image said it couldn’t be found at the specified location. Compare the requested image URL with the folder and filename you used for the cover.

#### 3. The display and the store’s records

The price on the screen alone can’t tell you what price the store set. The store uses the book number to look up the unit price in its own records and checks that it can accept the order and that the quantity is within bounds. Editing a number on the screen leaves the store’s records alone.

#### 4. A field can exist and still hold the wrong title

If the field is called `title` and the template asks for `titel`, the Rust part of the check tells you that field doesn’t exist. Both “Rust for Beginners” and “Introduction to Cloudflare” are strings, though. To tell which belongs to book 1, compare the store’s records with the actual heading.

#### 5. What was made, and when?

We can compile the program to Wasm ahead of time. Readers don’t compile Rust on their computers each time they open a book. For the cover, a usable copy of the picture at the same edge location could serve the next person. A quick response alone doesn’t tell us whether that copy was actually used.

#### 6. Use the three questions

Apply the questions from Section 1-8 one by one. The description passes the sharing test. Everyone can see it, so it goes into the shared HTML the Renderer makes. The name is personal. It depends on who arrived, so the Gate prepares it in a Server Island on each request. The quantity you’re choosing with the plus button can stay in the browser. You haven’t told the store about it yet, so a Client Island keeps track of it.

Now change one condition. Suppose you add “This author also wrote a book you bought before” at the end of the description. Could you show that sentence to everyone? The best clue to where it belongs is what you’d have to know to write it, wherever it happens to appear on the screen.

### Key terms

You don’t have to memorize every name. To retrace how the wrong name appeared on someone’s screen, try starting with the last table, “Who gets what?”

#### Opening a page and using it

| First seen | Term | A reminder |
|---|---|---|
| 1-1 | Browser | Software on your device that retrieves and puts together a page |
| 1-1 | URL | Text giving the location of a page or image |
| 1-1 | Server | A computer or program that takes requests and sends replies |
| 1-1 | Scheme | The part of a URL that tells the browser how to open it |
| 1-1 | Hostname | The name used to find where to connect |
| 1-1 | Path | The part identifying which page or image to request |
| 1-1 | IP address | A number identifying where to connect |
| 1-1 | DNS | The system for looking up an address by name |
| 1-1 | HTTP | Rules for making requests and sending replies |
| 1-1 | Request | A message from a browser or another program asking for something |
| 1-1 | Response | The server’s reply |
| 1-1 | Status code | Three digits telling you how a request turned out |
| 1-2 | Input value | A value a person gives a program, such as a quantity |
| 1-2 | Input validation | Checking whether a value meets the conditions for using it |
| 1-2 | Signing in | Establishing who you are so you can access your own information, such as your cart |
| 1-3 | CSS | A language for describing how text and images look |
| 1-3 | JavaScript | A language for writing programs that can run in a browser |
| 1-3 | DOM | A way for programs to read and change the document the browser builds |
| 1-3 | Front end | The part people see and interact with |
| 1-3 | Database | A way to organize and store information for searches and updates |
| 1-3 | Back end | The part that handles requests on the server |
| 1-3 | Template | A pattern with spaces for values |
| 1-3 | Server-side rendering (SSR) | Making HTML on the server in response to a request |

#### Getting ready to make a page in Rust

| First seen | Term | A reminder |
|---|---|---|
| 1-4 | Hermet | A tool for building websites in Rust |
| 1-4 | Rust | A programming language for giving a computer instructions |
| 1-4 | String of characters | A sequence of characters such as a book title |
| 1-4 | Type | What kind of data you have and what operations it supports |
| 1-4 | `String` | One of Rust’s types for strings |
| 1-4 | Struct | A type that groups named items |
| 1-4 | Field | An individual item in a struct |
| 1-4 | Build | The steps that turn a program into something you can run |

#### Where things run and what you can reuse

| First seen | Term | A reminder |
|---|---|---|
| 1-5 | Latency | A delay as information travels over a network |
| 1-5 | Cache | Temporary copies kept for reuse, or the system that keeps them |
| 1-5 | CDN | A network that delivers content from locations near the people asking for it |
| 1-5 | Edge | The part of the network close to its users |
| 1-5 | Cloudflare | A company with a worldwide network |
| 1-5 | Origin | Where a CDN goes to get the original content |
| 1-5 | Edge cache | Copies kept for reuse at a nearby network location |
| 1-6 | Cloudflare Workers | A service that runs programs on Cloudflare’s network |
| 1-6 | Worker | An individual program running on that service |
| 1-6 | Cloud | Using a provider’s computing or storage over a network |
| 1-6 | Local environment | Where you work and try things out on your own computer |
| 1-6 | Deployment | Delivering a program and getting it ready to run where people will use it |
| 1-7 | Source code | A program as people write it in a programming language |
| 1-7 | Compiling | Converting the code you wrote into instructions in another form |
| 1-7 | Compiler | The tool that does the conversion |
| 1-7 | Target | The intended destination you specify when compiling |
| 1-7 | WebAssembly (Wasm) | A common instruction format that supported environments can run |

#### Who gets what?

| First seen | Term | A reminder |
|---|---|---|
| 1-8 | Web framework | A tool with features for dividing up and connecting the work of a website |
| 1-8 | Gate | The entry point that receives every page request |
| 1-8 | Renderer | The part that makes shared HTML |
| 1-8 | Server Island | A component that makes HTML in the Gate for each request |
| 1-8 | Streaming | Delivering data in pieces so each can be used as it arrives |
| 1-8 | Client Island | A component that uses JavaScript in the browser to handle interactions |
| 1-9 | Web app | A website that does work in response to what a visitor does |

### On to the next chapter

It’s time to put the bookstore on your own computer. The first step is to pick a home for the Hidamari Books files. To spare ourselves the frustration of losing a file we just made, we’ll first check where new files will go. In Section 1-1 we read a line in the browser’s address bar to find the location of a page. Now let’s learn to read our own location inside the computer.

Next up — Chapter 2 — Setting up your development environment
