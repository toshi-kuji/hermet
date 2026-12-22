# Getting Started with Web Development in Rust

**Hermet v0.13.0** · In Section 2-7 you’ll first run the one-page site made by `hermet new`, then use the [bookstore practice files](../practice/src). Keep the `practice` folder with both editions of the book.

Follow the book step by step to learn Rust and web development with Cloudflare.

- **Volume 1 (Parts 1–3, Chapters 1–13).** Build your first site locally and prepare for deployment in Chapters 1–4. Then learn how Hermet displays shared, personalized, and interactive content.
- **Volume 2 (Parts 4–6, Chapters 14–28).** Build and test forms, storage, and login locally. Review Chapters 38 and 40 before going live with member data.
- **Volume 3 (Parts 7–9, Chapters 29–40).** Pick the topics you need in Part 7. Parts 8 and 9 cover projects and operations.

If you already build web apps in Rust, try the [Hermet Guide](https://hermet.build/guide) for a short overview or read [Appendix K](appendices/k.md) followed by [Chapters 10–13](chapter-10/10-01.md). For the exercises, complete the [Chapter 2 setup](chapter-02/02-01.md) first.

## Part 1 — Build your first website

### Chapter 1 — What can you build with Hermet?

- [1-1 How a web page reaches your screen](chapter-01/01-01.md) — Follow the title and cover on their way to your screen.
- [1-2 What the browser and server each do](chapter-01/01-02.md) — Use quantities and prices to decide who gets the final say.
- [1-3 The front end and the back end](chapter-01/01-03.md) — Separate the work of drawing the page from preparing its HTML.
- [1-4 What is Rust?](chapter-01/01-04.md) — See how Rust checks spelling and types in a book title example.
- [1-5 What is Cloudflare?](chapter-01/01-05.md) — Deliver the same cover to faraway readers.
- [1-6 What are Cloudflare Workers?](chapter-01/01-06.md) — Find out where a program runs when a request arrives.
- [1-7 What is WebAssembly?](chapter-01/01-07.md) — Follow Rust source code on its way to a form you can run.
- [1-8 What makes Hermet different?](chapter-01/01-08.md) — A name mix-up leads to three questions about sharing, personalization, and what can happen in the browser.
- [1-9 The web apps you’ll build](chapter-01/01-09.md) — Choose a route through the book by what you’d like to build.
- [Chapter 1 review — Back at Hidamari Books](chapter-01/01-review.md)

### Chapter 2 — Setting up your development environment

- [2-1 Find out where you’re working](chapter-02/02-01.md)
- [2-2 Get Rust and Cargo ready](chapter-02/02-02.md)
- [2-3 Check that you’re ready for WebAssembly](chapter-02/02-03.md)
- [2-4 Read a file in an editor](chapter-02/02-04.md)
- [2-5 Install the version of Hermet used in this book](chapter-02/02-05.md)
- [2-6 Create the bookstore project](chapter-02/02-06.md)
- [2-7 Start the local server](chapter-02/02-07.md)
- [2-8 Use an error to find what to fix](chapter-02/02-08.md)
- [Chapter 2 review — Where will you start tomorrow?](chapter-02/02-review.md)

### Chapter 3 — Hello, Hermet!

MVP 01 — The world’s smallest website

- [3-1 Find your way around the bookstore files](chapter-03/03-01.md)
- [3-2 Change the first heading](chapter-03/03-02.md)
- [3-3 Pass the store name from Rust](chapter-03/03-03.md)
- [3-4 Fill in the blanks in a template](chapter-03/03-04.md)
- [3-5 Add a business hours page](chapter-03/03-05.md)
- [3-6 Go back and forth between two pages](chapter-03/03-06.md)
- [3-7 Choose between a check and a build](chapter-03/03-07.md)
- [3-8 See a change through on your computer](chapter-03/03-08.md)
- [Chapter 3 review — When the store asks you to change closing time](chapter-03/03-review.md)

### Chapter 4 — Preparing to publish your site

MVP 02 — A profile site

- [4-1 What an account is for](chapter-04/04-01.md)
- [4-2 Check prices and limits](chapter-04/04-02.md)
- [4-3 Tell an account ID from permissions](chapter-04/04-03.md)
- [4-4 Read cloudflare.rs](chapter-04/04-04.md)
- [4-5 Check what would go live](chapter-04/04-05.md)
- [4-6 Read a workers.dev URL](chapter-04/04-06.md)
- [4-7 Follow an update through redeployment](chapter-04/04-07.md)
- [4-8 What to check on the dashboard](chapter-04/04-08.md)
- [Chapter 4 review — “Can we give out the address yet?”](chapter-04/04-review.md)

## Part 2 — Build web pages with HTML and Rust

### Chapter 5 — Displaying data in HTML

MVP 03 — An introduction card

- [5-1 Choosing variables and types](chapter-05/05-01.md)
- [5-2 Grouping the owner’s information in a struct](chapter-05/05-02.md)
- [5-3 Telling String and `&str` apart](chapter-05/05-03.md)
- [5-4 Making values for display](chapter-05/05-04.md)
- [5-5 Connecting the template and the type](chapter-05/05-05.md)
- [5-6 Displaying symbols as text](chapter-05/05-06.md)
- [5-7 Checking who owns a value and how borrowing works](chapter-05/05-07.md)
- [Chapter 5 review — How the same “Aki” reaches the screen](chapter-05/05-review.md)

### Chapter 6 — Building a list page

MVP 04 — A list of recommended books

- [6-1 Turning one book into data](chapter-06/06-01.md)
- [6-2 Choosing between arrays and Vec](chapter-06/06-02.md)
- [6-3 Taking books in order](chapter-06/06-03.md)
- [6-4 Repeating a component for one book](chapter-06/06-04.md)
- [6-5 Joining components with Markup](chapter-06/06-05.md)
- [6-6 A message for an empty shelf](chapter-06/06-06.md)
- [6-7 Moving a component to a separate file](chapter-06/06-07.md)
- [Chapter 6 review — Time to change the books on the shelf](chapter-06/06-review.md)

### Chapter 7 — Showing different pages at different URLs

MVP 05 — A book details page

- [7-1 Choosing what to do from a URL](chapter-07/07-01.md)
- [7-2 Reading manifest.rs](chapter-07/07-02.md)
- [7-3 Registering a route with Page::at](chapter-07/07-03.md)
- [7-4 Putting the book number in the path](chapter-07/07-04.md)
- [7-5 Getting the number out with RouteParams](chapter-07/07-05.md)
- [7-6 Telling Option and Result apart](chapter-07/07-06.md)
- [7-7 Branching with match and the question mark](chapter-07/07-07.md)
- [7-8 Returning a 404 for a missing book](chapter-07/07-08.md)
- [Chapter 7 review — The morning the picks changed places](chapter-07/07-review.md)

### Chapter 8 — Designing a consistent site

MVP 06 — A portfolio

- [8-1 Build a shared layout](chapter-08/08-01.md)
- [8-2 Give your pages the same top and bottom](chapter-08/08-02.md)
- [8-3 Reuse a card](chapter-08/08-03.md)
- [8-4 Write CSS for the whole site](chapter-08/08-04.md)
- [8-5 Change the look of just one part](chapter-08/08-05.md)
- [8-6 Put images in `static`](chapter-08/08-06.md)
- [8-7 Use a fixed URL with `public`](chapter-08/08-07.md)
- [8-8 Check the layout on a narrow screen](chapter-08/08-08.md)
- [Chapter 8 review — Trace the sunset back to its source](chapter-08/08-review.md)

### Chapter 9 — Building a static site

MVP 07 — A tech blog

- [9-1 Decide when to generate pages based on how often they change](chapter-09/09-01.md)
- [9-2 Follow what happens during the build](chapter-09/09-02.md)
- [9-3 Generate the introduction with `prerender`](chapter-09/09-03.md)
- [9-4 Prepare the article data](chapter-09/09-04.md)
- [9-5 Generate a page for each path with `prerender_each`](chapter-09/09-05.md)
- [9-6 Open an article from the list](chapter-09/09-06.md)
- [9-7 Use SSR alongside static pages](chapter-09/09-07.md)
- [Chapter 9 review — What happens when we add an article?](chapter-09/09-review.md)

## Part 3 — How Hermet works

### Chapter 10 — Speeding up a site with caching

MVP 08 — A clock on a page

- [10-1 Observe a response](chapter-10/10-01.md)
- [10-2 Return HTML that includes the time](chapter-10/10-02.md)
- [10-3 Find out what the browser stores](chapter-10/10-03.md)
- [10-4 Choose to cache at the edge](chapter-10/10-04.md)
- [10-5 Follow the Gate and the Shared Renderer](chapter-10/10-05.md)
- [10-6 Compare MISS and HIT](chapter-10/10-06.md)
- [10-7 Change the expiration time](chapter-10/10-07.md)
- [10-8 Keep a copy until the next deployment](chapter-10/10-08.md)
- [Chapter 10 review — What a stopped clock taught us](chapter-10/10-review.md)

### Chapter 11 — Making one part of a page dynamic

MVP 09 — A line showing the access time

- [11-1 Why does the clock stop?](chapter-11/11-01.md)
- [11-2 Choose the line to update](chapter-11/11-02.md)
- [11-3 Make a Server Island](chapter-11/11-03.md)
- [11-4 Mark the spot with data-island](chapter-11/11-04.md)
- [11-5 Check which parts are shared](chapter-11/11-05.md)
- [11-6 See what arrives first in the response](chapter-11/11-06.md)
- [11-7 Read async and await](chapter-11/11-07.md)
- [11-8 Reload and compare the two times](chapter-11/11-08.md)
- [Chapter 11 review — Where do we write the time?](chapter-11/11-review.md)

### Chapter 12 — Building components that run in the browser

MVP 10 — A click counter

- [12-1 Put a number in a variable](chapter-12/12-01.md)
- [12-2 Listen for a button click](chapter-12/12-02.md)
- [12-3 Give the counter its own Client Island](chapter-12/12-03.md)
- [12-4 Name your own element](chapter-12/12-04.md)
- [12-5 Keep looks and behavior together](chapter-12/12-05.md)
- [12-6 Compare two ways of working with the DOM](chapter-12/12-06.md)
- [12-7 Keep a separate count for each component](chapter-12/12-07.md)
- [12-8 Reload to start over](chapter-12/12-08.md)
- [Chapter 12 review — When is “just once”?](chapter-12/12-review.md)

### Chapter 13 — Choosing how to display each part of a page

MVP 11 — A product page with a quantity selector

- [13-1 Share product information](chapter-13/13-01.md)
- [13-2 Separate out information for each visit](chapter-13/13-02.md)
- [13-3 Keep the quantity on the screen](chapter-13/13-03.md)
- [13-4 Combine the two kinds of Island](chapter-13/13-04.md)
- [13-5 Load when needed](chapter-13/13-05.md)
- [13-6 Check what appears without JavaScript](chapter-13/13-06.md)
- [13-7 Decide where to keep state](chapter-13/13-07.md)
- [Chapter 13 review — Read a page from Hidamari Books again](chapter-13/13-review.md)

## Part 4 — Accept input from users

### Chapter 14 — Your first form

MVP 12 — A contact form

- [14-1 Give each field a name](chapter-14/14-01.md)
- [14-2 Read GET, POST, and the request body](chapter-14/14-02.md)
- [14-3 Accept submissions with Form::at](chapter-14/14-03.md)
- [14-4 Read the fields in Rust](chapter-14/14-04.md)
- [14-5 Recognize input that’s all whitespace](chapter-14/14-05.md)
- [14-6 Redirect with 303 on success](chapter-14/14-06.md)
- [14-7 Return 422 for invalid input](chapter-14/14-07.md)
- [14-8 Keep the input so customers can correct it](chapter-14/14-08.md)
- [Chapter 14 review — Where are the words you wrote?](chapter-14/14-review.md)

### Chapter 15 — Building a form that’s easy to use

MVP 13 — A confirmation page before submission

- [15-1 Separate writing, reviewing, and sending](chapter-15/15-01.md)
- [15-2 Add a review screen](chapter-15/15-02.md)
- [15-3 Go back to editing](chapter-15/15-03.md)
- [15-4 Guard against duplicate submissions](chapter-15/15-04.md)
- [15-5 Compare checks on both sides](chapter-15/15-05.md)
- [15-6 Use the keyboard](chapter-15/15-06.md)
- [15-7 Prepare for submissions from other sites](chapter-15/15-07.md)
- [Chapter 15 review — How far did the question get?](chapter-15/15-review.md)

### Chapter 16 — Building a web API

MVP 14 — A keyword search

- [16-1 Ask for just the data from the page](chapter-16/16-01.md)
- [16-2 Choose a JSON structure](chapter-16/16-02.md)
- [16-3 Convert values with Serde](chapter-16/16-03.md)
- [16-4 Build a search endpoint](chapter-16/16-04.md)
- [16-5 Read the query string](chapter-16/16-05.md)
- [16-6 Make a request with fetch](chapter-16/16-06.md)
- [16-7 Display results safely](chapter-16/16-07.md)
- [16-8 Tell empty input, waiting, and failure apart](chapter-16/16-08.md)
- [Chapter 16 review — “I’m pretty sure it had the word Rust…”](chapter-16/16-review.md)

### Chapter 17 — Sending email

MVP 15 — An email notification

- [17-1 Decide where the email should go](chapter-17/17-01.md)
- [17-2 Understand bindings](chapter-17/17-02.md)
- [17-3 Bind a recipient in the configuration](chapter-17/17-03.md)
- [17-4 Check the notification locally](chapter-17/17-04.md)
- [17-5 Find out what it takes to send real email](chapter-17/17-05.md)
- [17-6 Cut down on unwanted mail](chapter-17/17-06.md)
- [17-7 Choose how precise a rate limit should be](chapter-17/17-07.md)
- [Chapter 17 review — How far did we follow one message?](chapter-17/17-review.md)

## Part 5 — Store data on Cloudflare

### Chapter 18 — Database basics

MVP 16 — A book list backed by D1

- [18-1 Make it easier to add books](chapter-18/18-01.md)
- [18-2 Get to know D1 and SQLite](chapter-18/18-02.md)
- [18-3 Choose the columns and rows of a table](chapter-18/18-03.md)
- [18-4 Find books with SQL](chapter-18/18-04.md)
- [18-5 Prepare the initial data](chapter-18/18-05.md)
- [18-6 Create the table locally](chapter-18/18-06.md)
- [18-7 Declare a shared read](chapter-18/18-07.md)
- [18-8 Turn rows into structs](chapter-18/18-08.md)
- [Chapter 18 review — Look for a book missing from the shelf](chapter-18/18-review.md)

### Chapter 19 — Adding, updating, and deleting data

MVP 17 — A to-do list for the bookstore

- [19-1 Lay out the four operations](chapter-19/19-01.md)
- [19-2 Add a task](chapter-19/19-02.md)
- [19-3 List unfinished tasks](chapter-19/19-03.md)
- [19-4 Mark a task done](chapter-19/19-04.md)
- [19-5 Delete tasks](chapter-19/19-05.md)
- [19-6 Pass values safely to SQL](chapter-19/19-06.md)
- [19-7 Separate where we read and write](chapter-19/19-07.md)
- [19-8 Decide how to respond on failure](chapter-19/19-08.md)
- [Chapter 19 review — How many sticky notes are left?](chapter-19/19-review.md)

### Chapter 20 — Showing changes on the page

MVP 18 — A bulletin board

- [20-1 Reproducing a stale page](chapter-20/20-01.md)
- [20-2 Measuring the delay between saving and seeing a change](chapter-20/20-02.md)
- [20-3 Using a purge](chapter-20/20-03.md)
- [20-4 Updating a single page](chapter-20/20-04.md)
- [20-5 Updating pages together with tags](chapter-20/20-05.md)
- [20-6 Preparing for delayed updates](chapter-20/20-06.md)
- [20-7 How local development differs from production](chapter-20/20-07.md)
- [Chapter 20 review — What time does the reading group start?](chapter-20/20-review.md)

### Chapter 21 — Storing small pieces of data in KV

MVP 19 — An announcement banner

- [21-1 Looking up a value by name](chapter-21/21-01.md)
- [21-2 Setting up storage for the bookstore](chapter-21/21-02.md)
- [21-3 Saving the notice](chapter-21/21-03.md)
- [21-4 Reading shared data](chapter-21/21-04.md)
- [21-5 Setting an expiration time](chapter-21/21-05.md)
- [21-6 How long a change takes to reach readers](chapter-21/21-06.md)
- [21-7 Choosing between KV and D1](chapter-21/21-07.md)
- [Chapter 21 review — Replacing a single line](chapter-21/21-review.md)

### Chapter 22 — Storing files in R2

MVP 20 — An image gallery

- [22-1 Bringing files together](chapter-22/22-01.md)
- [22-2 Setting up a bucket](chapter-22/22-02.md)
- [22-3 Storing the covers](chapter-22/22-03.md)
- [22-4 Reading and displaying the covers](chapter-22/22-04.md)
- [22-5 Deciding what to make public](chapter-22/22-05.md)
- [22-6 Checking the format and size](chapter-22/22-06.md)
- [22-7 Linking covers to D1](chapter-22/22-07.md)
- [Chapter 22 review — Changing the color of the sunrise](chapter-22/22-review.md)

### Chapter 23 — Running tasks on a schedule

MVP 21 — An information dashboard

- [23-1 Bringing in information from outside](chapter-23/23-01.md)
- [23-2 Reading JSON](chapter-23/23-02.md)
- [23-3 Choosing a time to run](chapter-23/23-03.md)
- [23-4 Writing the update](chapter-23/23-04.md)
- [23-5 Running the job once locally](chapter-23/23-05.md)
- [23-6 Dividing the work between D1 and KV](chapter-23/23-06.md)
- [23-7 Handling stale information and failures](chapter-23/23-07.md)
- [Chapter 23 review — Handing over a morning job](chapter-23/23-review.md)

## Part 6 — Build a site where people can sign in

### Chapter 24 — How sessions work

MVP 22 — A site that remembers a name

- [24-1 Connecting two visits](chapter-24/24-01.md)
- [24-2 Checking cookies](chapter-24/24-02.md)
- [24-3 Following a session](chapter-24/24-03.md)
- [24-4 Choosing storage and an expiration time](chapter-24/24-04.md)
- [24-5 Personalizing the name in the greeting](chapter-24/24-05.md)
- [24-6 Signing out](chapter-24/24-06.md)
- [24-7 Checking in another browser](chapter-24/24-07.md)
- [Chapter 24 review — Back in the same seat](chapter-24/24-review.md)

### Chapter 25 — Verifying identity by email

MVP 23 — A one-time code

- [25-1 Telling authentication and authorization apart](chapter-25/25-01.md)
- [25-2 Choosing a code](chapter-25/25-02.md)
- [25-3 Setting up EmailLogin](chapter-25/25-03.md)
- [25-4 Reading the local email](chapter-25/25-04.md)
- [25-5 Trying a wrong code](chapter-25/25-05.md)
- [25-6 Registering a member](chapter-25/25-06.md)
- [25-7 Enforcing time and attempt limits](chapter-25/25-07.md)
- [25-8 Cleaning up expired requests](chapter-25/25-08.md)
- [Chapter 25 review — Three emails and one member](chapter-25/25-review.md)

### Chapter 26 — Building a members-only page

MVP 24 — A members-only account page

- [26-1 Deciding who gets in](chapter-26/26-01.md)
- [26-2 Restricting access with only_for](chapter-26/26-02.md)
- [26-3 Getting back after sign-in](chapter-26/26-03.md)
- [26-4 Showing personal information](chapter-26/26-04.md)
- [26-5 Separating membership categories](chapter-26/26-05.md)
- [26-6 Comparing 401 and 403](chapter-26/26-06.md)
- [26-7 Restricting who can submit a form](chapter-26/26-07.md)
- [Chapter 26 review — A day that started with a bookmark](chapter-26/26-review.md)

### Chapter 27 — Working with each member’s own data

MVP 25 — A shelf of favorites

- [27-1 Whose star is it?](chapter-27/27-01.md)
- [27-2 Link books to members](chapter-27/27-02.md)
- [27-3 Add and remove stars](chapter-27/27-03.md)
- [27-4 Read just your own shelf](chapter-27/27-04.md)
- [27-5 Show the shelf alongside shared descriptions](chapter-27/27-05.md)
- [27-6 Compare the two readers’ screens](chapter-27/27-06.md)
- [Chapter 27 review — Same book, separate stars](chapter-27/27-review.md)

### Chapter 28 — Downloading files

MVP 26 — Your own CSV file

- [28-1 Read the separators in CSV](chapter-28/28-01.md)
- [28-2 Write CSV one row at a time in Rust](chapter-28/28-02.md)
- [28-3 Create a private download endpoint](chapter-28/28-03.md)
- [28-4 Check the member](chapter-28/28-04.md)
- [28-5 Handle text that looks like a formula](chapter-28/28-05.md)
- [28-6 Check for anyone else’s rows](chapter-28/28-06.md)
- [Chapter 28 review — A book to keep after leaving the store](chapter-28/28-review.md)

## Part 7 — Explore advanced Cloudflare features

### Chapter 29 — Putting time-consuming work on a queue

MVP 27 — Taking requests for background work

- [29-1 Separate acceptance from completion](chapter-29/29-01.md)
- [29-2 Put jobs in a queue](chapter-29/29-02.md)
- [29-3 Take jobs out and process them](chapter-29/29-03.md)
- [29-4 Avoid doing the same work twice on a retry](chapter-29/29-04.md)
- [29-5 Recover failed jobs](chapter-29/29-05.md)
- [Chapter 29 review — What did we count three of?](chapter-29/29-review.md)

### Chapter 30 — Sharing state across users

MVP 28 — A shared counter

- [30-1 What happens if we count at the same time?](chapter-30/30-01.md)
- [30-2 What Durable Objects do](chapter-30/30-02.md)
- [30-3 Call the same name](chapter-30/30-03.md)
- [30-4 Save the count](chapter-30/30-04.md)
- [30-5 Click from two screens at once](chapter-30/30-05.md)
- [Chapter 30 review — One more book for the group](chapter-30/30-review.md)

### Chapter 31 — Communicating in real time

MVP 29 — A reading group chat

- [31-1 Why keep a connection open?](chapter-31/31-01.md)
- [31-2 Set up a WebSocket endpoint](chapter-31/31-02.md)
- [31-3 Give each book its own room](chapter-31/31-03.md)
- [31-4 Send messages to the room](chapter-31/31-04.md)
- [31-5 Connect the browser](chapter-31/31-05.md)
- [31-6 Try disconnecting and coming back](chapter-31/31-06.md)
- [Chapter 31 review — A line arrives without a click](chapter-31/31-review.md)

### Chapter 32 — Receiving notifications from other services

MVP 30 — An arrivals board

- [32-1 Get updates with a webhook](chapter-32/32-01.md)
- [32-2 Set up a receiving endpoint](chapter-32/32-02.md)
- [32-3 Check the signature](chapter-32/32-03.md)
- [32-4 Recognize the same notification](chapter-32/32-04.md)
- [32-5 Save notifications and display them](chapter-32/32-05.md)
- [Chapter 32 review — Another call about number 71](chapter-32/32-review.md)

### Chapter 33 — Building a site that works offline

MVP 31 — An offline manual

- [33-1 What does a Service Worker do?](chapter-33/33-01.md)
- [33-2 Save articles in advance](chapter-33/33-02.md)
- [33-3 Include images and fonts](chapter-33/33-03.md)
- [33-4 Switch to a new version](chapter-33/33-04.md)
- [33-5 Disconnect and search](chapter-33/33-05.md)
- [Chapter 33 review — What we could open on a morning without a connection](chapter-33/33-review.md)

## Part 8 — Capstone projects

### Chapter 34 — Building a small online store

Capstone 1 — A small online bookstore

- [34-1 Decide where to stop before payment](chapter-34/34-01.md)
- [34-2 Map out the screens](chapter-34/34-02.md)
- [34-3 Design the tables](chapter-34/34-03.md)
- [34-4 Choose a product](chapter-34/34-04.md)
- [34-5 Build the cart](chapter-34/34-05.md)
- [34-6 Add sign-in](chapter-34/34-06.md)
- [34-7 Show each member their own details](chapter-34/34-07.md)
- [34-8 Share product information](chapter-34/34-08.md)
- [34-9 Let the administrator make updates](chapter-34/34-09.md)
- [34-10 Test with two customers](chapter-34/34-10.md)
- [Chapter 34 review — Recommending one book to two people](chapter-34/34-review.md)

### Chapter 35 — Building a site where readers can contribute

Capstone 2 — A shared knowledge base

- [35-1 Read an article](chapter-35/35-01.md)
- [35-2 Organize articles with tags](chapter-35/35-02.md)
- [35-3 Search for articles](chapter-35/35-03.md)
- [35-4 Add sorting and pagination](chapter-35/35-04.md)
- [35-5 Submit a post](chapter-35/35-05.md)
- [35-6 Review a post as an editor](chapter-35/35-06.md)
- [35-7 Approve and publish](chapter-35/35-07.md)
- [35-8 Make changes succeed or fail together](chapter-35/35-08.md)
- [35-9 Refresh stale lists](chapter-35/35-09.md)
- [35-10 Export your own posts](chapter-35/35-10.md)
- [Chapter 35 review — A page makes its way from a notebook to readers](chapter-35/35-review.md)

### Chapter 36 — Building a content-rich website

Capstone 3 — An online dictionary

- [36-1 Organize the material](chapter-36/36-01.md)
- [36-2 Decide when to generate the pages](chapter-36/36-02.md)
- [36-3 Search the definitions](chapter-36/36-03.md)
- [36-4 Work with images, audio, and video](chapter-36/36-04.md)
- [36-5 Read offline](chapter-36/36-05.md)
- [36-6 Measure the time until you can read](chapter-36/36-06.md)
- [Chapter 36 review — Look up a word you heard as “ten”](chapter-36/36-review.md)

## Part 9 — Run a web service in production

### Chapter 37 — Testing and debugging

- [37-1 Test a small function](chapter-37/37-01.md)
- [37-2 Repeat the test with cargo test](chapter-37/37-02.md)
- [37-3 Find out what hermet check covers](chapter-37/37-03.md)
- [37-4 Investigate with developer tools](chapter-37/37-04.md)
- [37-5 Check the response](chapter-37/37-05.md)
- [37-6 Automate browser actions](chapter-37/37-06.md)
- [37-7 Test authentication and caching together](chapter-37/37-07.md)
- [37-8 Record the differences from production](chapter-37/37-08.md)
- [Chapter 37 review — Make it possible to check the same things tomorrow](chapter-37/37-review.md)

### Chapter 38 — Security basics

- [38-1 Revisit input and output boundaries](chapter-38/38-01.md)
- [38-2 Find out what HTTPS and TLS protect](chapter-38/38-02.md)
- [38-3 Limit what can load](chapter-38/38-03.md)
- [38-4 Protect sessions](chapter-38/38-04.md)
- [38-5 Choose the right rate limit](chapter-38/38-05.md)
- [38-6 Store secrets](chapter-38/38-06.md)
- [38-7 Check what’s public](chapter-38/38-07.md)
- [38-8 Review before publishing](chapter-38/38-08.md)
- [Chapter 38 review — The seventh customer](chapter-38/38-review.md)

### Chapter 39 — Custom domains and SEO

- [39-1 Connecting a name to a new destination](chapter-39/39-01.md)
- [39-2 Check the requirements for a custom domain](chapter-39/39-02.md)
- [39-3 Check HTTPS](chapter-39/39-03.md)
- [39-4 Choose a canonical URL](chapter-39/39-04.md)
- [39-5 Generate a sitemap](chapter-39/39-05.md)
- [39-6 Give crawlers directions](chapter-39/39-06.md)
- [39-7 Add structured data](chapter-39/39-07.md)
- [39-8 Measure page views and visits](chapter-39/39-08.md)
- [Chapter 39 review — Before we print 1,000 bookmarks](chapter-39/39-review.md)

### Chapter 40 — Deploying to production and keeping the site running

- [40-1 Keep development and production separate](chapter-40/40-01.md)
- [40-2 Switch modes](chapter-40/40-02.md)
- [40-3 Plan the order of D1 changes](chapter-40/40-03.md)
- [40-4 Record your work in Git](chapter-40/40-04.md)
- [40-5 Run checks with GitHub Actions](chapter-40/40-05.md)
- [40-6 Trace a problem through the logs](chapter-40/40-06.md)
- [40-7 Spot a rise in costs](chapter-40/40-07.md)
- [40-8 Update and verify again](chapter-40/40-08.md)
- [Chapter 40 review — A bookmark that still works tomorrow](chapter-40/40-review.md)

## Appendices

- [Appendix A — Rust syntax at a glance](appendices/a.md)
- [Appendix B — Ownership, borrowing, and lifetimes in pictures](appendices/b.md)
- [Appendix C — Option, Result, and the question mark](appendices/c.md)
- [Appendix D — The basics of asynchronous work](appendices/d.md)
- [Appendix E — HTTP status codes](appendices/e.md)
- [Appendix F — Getting started with SQL and SQLite](appendices/f.md)
- [Appendix G — Hermet CLI commands](appendices/g.md)
- [Appendix H — Settings in cloudflare.rs](appendices/h.md)
- [Appendix I — Choosing Cloudflare services](appendices/i.md)
- [Appendix J — Reading compiler errors](appendices/j.md)
- [Appendix K — Builder, Gate, Shared Renderer, and Patcher](appendices/k.md)
- [Appendix L — Working with AI and hermet agents](appendices/l.md)
- [Appendix M — A bookstore in two languages](appendices/m.md)
