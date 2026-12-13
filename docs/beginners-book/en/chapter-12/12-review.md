## Chapter 12 review — When is “just once”?

We go to put away the picture book box and find a thin little book left at the bottom. If we still had the page open with the original numbers, all we’d have to do is press the picture book button one more time. Once we’ve closed it, we’ll have to count the picture books on the table again or add one to the number in the ledger.

With this little tool we’ve said “just once” several times. Write it just once, set it up just once, increase the number just once. Where did each “once” begin and end?

### One page, two boxes, four clicks

When we took out three picture books and one chapter book, the two boxes in front of us both had the same shape of button. The people making the page wrote the button template in just one place. We chose that shape twice. On the screen, we pressed once per book to count them.

| What we did | How many times? | Where can we tell? |
|---|---|---|
| Wrote the shape of the button | In one place | The `button` in the component HTML |
| Put it on the page | In two places | The `{counter}` under each of two headings |
| Put the first 0 in a variable | Once per box, twice in all | Inside `connectedCallback` |
| Increased the count and copied the number | Three times for picture books, once for chapter books | The two lines that run on a click |

The number of lines we wrote differed from the number of times they ran. What’s more, when we opened a fresh page in another tab, setup began from the start on that page, too. It’s like putting another copy of the table above right next to it.

### What changes on whose screen?

Let’s put this chapter’s counter in a one-row table.

| Counter | Whose screen? | What changes? | Where’s the count? |
|---|---|---|---|
| Chapter 12 — Counting button | Only the tab where the person clicked | The displayed book count for the box whose button they clicked | Just a variable in that tab. It never reaches the server, the next tab, or even the same tab after reloading |

Later we’ll compare this row with Chapter 19, where we keep a record of the result of a press, Chapter 30, where several people press at the same time, and Chapter 31, where we let other people’s screens know someone pressed, too. Each time we’ll ask the same question. What changes on whose screen?

### Before you hand over the component

Before handing your component to someone else, compare where you wrote it with where it actually runs. Though we wrote it all together in `counter.html`, the JavaScript the browser uses came in a separate file. Even when class names matched in HTML and CSS, we couldn’t always use the names from before the build as they were to search in JavaScript. And a component’s `<script>` becomes a public file anyone can request, including people who haven’t signed in. Leave out anything you wouldn’t want others to see.

### Check your understanding

1. In one box, suppose you move the line that sets up the first 0 to the start of the function that receives a click. Can you say in order which numbers you’ll see on the screen when you press three times?
2. The “Picture books” button works correctly. Press “Chapter books” and the number on the picture book button changes. Which name’s setup line would you check first?
3. You moved the component from Light DOM to Shadow DOM. It looks the same, but the code stopped where it looks for the button. Where did we start our search in this example?
4. You now have 3 under “Picture books”. Open the same URL in a new tab and the browser might be able to use the same JavaScript file. Why do you still get 0 books?
5. Aki says, “At the event, I’d like several staff members to press each time they take out a book. I just want to know the total.” Can we get that total with our current button?

### Answers and explanations

#### 1 How to keep counting from the first press

It’s 1, 1, 1. Each time we start by setting up a 0 and then add just once. To keep counting from the previous value, put the line that sets up 0 back among the jobs to do when the box connects to the document.

#### 2 Which number did we find?

Look at which number `shown` points to. For example, if both boxes look for the first number from `document`, they’ll write their answers in the same place. In our final version we start from `this`, which points to the box itself.

#### 3 One step to get inside

We specified `shadowrootmode="open"` and went through `this.shadowRoot` to get inside. We used the same starting point to look for both the number and the button.

#### 4 The same file gives us separate zeros

What stays in the file is how to set up the count and how to increase it. The 3 in a variable on the page we opened earlier never becomes part of that file.

#### 5 Count separately and add together

We need some way to gather the numbers from each screen. Our two lines have no job that tells the store who pressed how many times on which screen. If everyone copies their numbers onto paper at the end and adds them up, it looks as though we can still use our current button.

If we want to see even the total on the screen without copying onto paper, we need a place to keep a single combined count of presses by several people on separate screens. We’ll make that in Chapter 30 with our shared counter. If we want to let the other staff members’ screens know right away when the total changes, we’ll use the approach in Chapter 31 as well.

### Key terms

#### Working with numbers in JavaScript

| First seen | Term | A reminder |
|---|---|---|
| 12-1 | Addition assignment | Adds the number on the right and stores the result in the same variable (`+=`) |
| 12-1 | const | A JavaScript declaration that says we won’t reassign a name to a different value once we’ve given it one |
| 12-1 | String in JavaScript | Can be used as a function that converts a value to a string |
| 12-1 | JavaScript module | A unit of JavaScript that can keep its names separate from other code. Here it runs once the browser has read all the HTML. |

#### Elements on the page and how they look

| First seen | Term | A reminder |
|---|---|---|
| 12-1 | span | An element that groups part of the text in a paragraph |
| 12-1 | document | Represents the document the browser is working with now |
| 12-1 | querySelector | A method that finds the first element matching a specified condition |
| 12-1 | textContent | Where we read and write the text inside an element |
| 12-5 | font-size | The CSS property that specifies text size |

#### Listening for a button click

| First seen | Term | A reminder |
|---|---|---|
| 12-2 | Event | Lets a program know something happened, such as a click |
| 12-2 | Arrow function | A way of writing a function in JavaScript with an arrow |
| 12-2 | addEventListener | A method that registers the function you want called when an event arrives |

#### Custom elements and their behavior

| First seen | Term | A reminder |
|---|---|---|
| 12-3 | Client Island | A component in `src/components/` with one `<script type="module">` that runs in the browser. The HTML arrives with the page and the JavaScript in a separate file. |
| 12-4 | Custom element | An HTML element whose name and behavior you can choose yourself |
| 12-4 | this | Here, the custom element itself that the browser has just started up |
| 12-4 | customElements | Where the browser manages custom element names and behaviors |
| 12-4 | define | A method that registers a custom element’s name and behavior together |
| 12-4 | Class | A definition describing how individual things of the same kind behave |
| 12-4 | HTMLElement | The base class for HTML elements |
| 12-4 | extends | Specifies which class to inherit behavior from |
| 12-4 | connectedCallback | A method called when a custom element connects to the document |

#### Looking inside a custom element

| First seen | Term | A reminder |
|---|---|---|
| 12-6 | Light DOM | Elements inside a custom element that we can reach by following the same path as the rest of the page |
| 12-6 | Shadow DOM | A way for an element to hold a group of contents separate from the document’s main tree |
| 12-6 | shadowrootmode | An attribute specifying how to make a Shadow DOM on the parent element |
| 12-6 | Declarative Shadow DOM | A way to supply the contents of a Shadow DOM in HTML |
| 12-6 | shadowRoot | Here, the property that lets us get the starting point of a Shadow DOM made with open from the outer element |

### On to the next chapter

Imagine replacing the headings on the two boxes with the titles of two books. It looks as though we could use the button that counted “How many did we take out?” to count “How many would we like?”, too. Next we’ll put a line prepared for this person and a button that responds when they press it on a page listing book titles. Where should each of the three jobs go? As we put together a product page, we’ll answer the three questions from Chapter 1 about sharing, personalization, and what we can do in the browser.

Next up — Chapter 13 — Choosing how to display each part of a page
