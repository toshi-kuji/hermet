## Chapter 13 review — Read a page from Hidamari Books again

Back in Chapter 1, when you wanted a friend to see a page you’d made, telling them the location of a file on your computer didn’t help. Their computer didn’t have that file. If you give them the URL of a website, then, will they get the page exactly as you see it?

By now you can probably ask a question of your own. “Which part?”

### Back to Figure 1-1

Let’s put part of our first product page back on paper. In the figure in Chapter 1, we hadn’t pressed “+” yet. Let’s go one step farther here, to the point where Tanaka has pressed “+” once.

```text
Hidamari Books                       Hello, Tanaka
                                     Cart (2)

Rust for Beginners
Author   Taro Yamada
Price    ¥2,800
In stock

Quantity  [ − ]  2  [ + ]            [ Add to cart ]
```

Figure 13-9  Tanaka’s screen has a 2 under the greeting and a 2 under the book. Tanaka hasn’t pressed “Add to cart” yet.

Here Tanaka sends the URL for this one book to a friend, Suzuki. Suzuki is signed in under Suzuki’s own name and has five books in the cart.

Before you read on, try penciling a short note beside each line of Figure 13-9. Put down one of “Shared”, “Server Island”, or “Client Island”. If you hesitate on a line, add a little note about which experiment from this chapter might help you decide.

Once you’ve done that, think about what Suzuki can read first on the screen.

It’s the same title, *Rust for Beginners*, the name Taro Yamada, and the price of ¥2,800 a copy. Remember in 13-1 how the time we made the shelf was the same on both visits? Just as we put the titles and prices on the shelf then, this store can put this part in the shared HTML made by the Renderer. Tanaka wanted to recommend this particular book, and we managed to get the same book to Suzuki.

At the top, meanwhile, we want a greeting for Suzuki and “Cart (5)”. In 13-2, we wrote the access time afresh for every request. In the same way, the store can check who’s here now, look up just that person’s information, and use a Server Island to make what goes in that spot. We won’t write in the previous visitor’s name ahead of time. That’s for the same reason that in 13-2 we put only a message anyone could read in the spot before the swap.

How about the quantity below the book? On this page from Chapter 1, we start at 1 copy. Tanaka’s press of “+” brought the quantity under consideration to 2 in a Client Island in Tanaka’s browser. It’s just like the second tab starting with 0 copies in 13-4. What Suzuki got was a URL that takes you to the book. The number Tanaka was still thinking about isn’t in the URL.

What we actually built in Chapter 13 went as far as choosing from two possible books starting with 0 copies each. Here we used a time that changes on each visit in place of a greeting or a cart. We don’t yet have a place to sign in or a way to tell the store what numbers we chose and save them. What we’ve called the quantity in this chapter corresponds to the “Quantity” field in Figure 13-9.

Go back to Figure 13-9 and point to the top 2 and the bottom 2. The top 2 is the cart count, and the bookstore knew it. That’s how many books were already in the cart even before Tanaka started making this choice. The bottom 2 is the quantity, and so far only Tanaka’s end knows it.

We came to handle those two 2s in separate places by thinking about who gets what on Tanaka’s and Suzuki’s screens, which at first looked like the same book. As long as no one’s pressed “Add to cart” yet, there’s no reason to add the bottom 2 to the top 2.

### We have answers to the three questions

Back in Section 1-8 we came up with three questions to ask whenever we add one thing to a page and promised, “We’ll check in Chapter 13.” Now we have our answers.

1. **Sharing** — Is this information the same for everyone?
2. **Personalization** — Does this information vary from one person to the next?
3. **In the browser** — Can the browser handle this entirely on its own?

We said yes to sharing for the titles and prices, put them on the shelf, and used them for the second request, too. Our evidence was the time we made the shelf, the same both times in 13-1. We made the line that got a yes to personalization in a Server Island for each request. We saw the access time advance with each new request in 13-2. For the quantities that got a yes to the browser question, we changed them just on the screen in a Client Island. However often we pressed in 13-3, we got no more requests to the bookstore.

The predictions we wrote on paper in 1-8 held up when we tried things with our own hands. This chapter also added two things.

First, the personalization question got a little broader. The access time changed each time even though it was still you opening the page. Server Islands take care of things that vary per request as well as things that vary by user.

Second, there were spots where we couldn’t settle on just one answer. The first 0 on the quantity button got a yes to sharing and went on the shelf. The number after a press got a yes to the browser question and stayed in the browser. Even in the same spot, who’s responsible changes depending on which moment the value belongs to. If someone wants to carry on at home, as the organizer did in 13-7, the very same quantity can even move over to the personalization question.

### Whose job is “Add to cart”?

Let’s use the words we have now to return to the question we started thinking about at the end of 1-1 and followed in 1-2. Tanaka presses “Add to cart”. How should the browser and server divide up the job?

The browser receives the click and tells the store which book to add and how many copies. At the bookstore we check whose request we can treat this as. Does the book they chose exist? Is the quantity within the range we can accept? Is it in stock now? How much does it cost? We can’t just trust the numbers that were showing on someone’s screen.

We can say the cart has changed once the bookstore has managed to add the books. Even if Tanaka could select two copies on the screen, if the book sold out and the store couldn’t add them, “Cart (2)” stays as it was. We’d want to make sure Tanaka knows we couldn’t add them, too.

Put it in terms of the three questions. While Tanaka is deciding how many copies to pick, it’s a yes to the browser question. From the moment Tanaka presses “Add to cart”, though, the quantity becomes information about Tanaka’s cart, a yes to the personalization question. We can’t finish this entirely inside the browser, so we need to deliver the request to the bookstore and check it there.

### Check your understanding

1. You see the same price in two tabs. Is that enough to tell you we reused HTML we made once? What could you record alongside it to make that easier to check?
2. The shelf creation times match. The access times differ. In each of the two tabs you chose one copy of *Introduction to Cloudflare*. Does ending up with 1 copy in both mean the pages share the chosen quantity?
3. You set *Rust for Beginners* to 2 copies, folded the quantity section away, and opened it again. There were still 2 copies. After reloading the page and opening the same section, you had 0 copies. What was different?
4. Even after opening both sections there’s just one row recording a request for the JavaScript file that handles quantities. Why, when the second book has buttons, too?
5. The message “The access time will appear here.” stayed on the screen. Did the server fail to make the time? Where should you look, and what should you look for?
6. Someone suggests putting the chosen quantities in the shared HTML so we can read them back on another device when we get home. Can we count on seeing the same thing the next day that way? Name two problems.
7. Remember the star for favorites we considered in 1-8. Someone asks, “I’d like it to change color on the spot when I press, and still be starred when I open it on my computer at home.” Answer the three questions one by one. What goes where?

### Answers and explanations

#### 1 The price and the shelf time

Even if we remake the page, it’ll look the same if the price hasn’t changed. Put in a clock we read only when we make the shelf, wait a few seconds, and request the page again, and we can compare the top time to see whether it changes. In our local experiment we can also check for a `HIT` in the page’s `x-hermet-renderer-cache` response header as we did in Chapter 10. In production this line can have values besides `MISS` and `HIT`, so read it alongside the time marker.

#### 2 One copy each

No. Just after we opened the second sheet it had 0 copies. Each changed its own number and arrived at the same 1 copy. Compare at a point where you’ve chosen different quantities, too.

#### 3 Open the section you closed

While it was folded away, the same component stayed on the same page. When we reloaded, the new component’s `count` started at 0 and there was nowhere for it to receive the previous 2.

#### 4 One file for both books

Both books use the same `x-counter`. The JavaScript file only needs to arrive once. The individual components each hold their own quantity.

#### 5 Look for the time that arrived

We can’t tell yet. In Network, look at Response for the page. Check for both the first message and, farther down, the paragraph with the time wrapped in a `hermet-patch` tag. Even if the paragraph arrives, without the Patcher running in the browser it stays out of sight with `hidden` still on the wrapper and the message stays at the marker.

#### 6 Sharing and saving

We’d be giving other people the numbers one person chose. What’s more, there’s no guarantee HTML we can use several times will last until tomorrow. We need to check whose record we’re keeping, save it, and make a way to deliver it back to that person.

#### 7 Where the star goes

The color changing as soon as we press gets a yes to the browser question. We can change it right there in a Client Island. Wanting it still starred on the computer at home gets a yes to personalization. Check whose star it is, leave it with the bookstore, and on the next visit read back just that person’s stars in a Server Island. The shape of the star and the spot for it next to the book title get a yes to sharing, so they can go on the shelf. All three answers live together in one star. We’ll actually build the part that saves and reads it back in Chapter 27.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 13-3 | hidden | An HTML attribute that keeps the element out of view for now |
| 13-3 | block | Here, a value of display that lays an element out with a line break before and after it |
| 13-3 | `+` | In a selector, picks the immediately following element with the same parent |
| 13-5 | Lazy loading | Waiting to load something until around the time we need it |
| 13-5 | `<details>` | A tag that lets us open and close its contents |
| 13-5 | `<summary>` | The tag for a heading that stays visible even when the contents are closed |
| 13-5 | for | An attribute that gives the name of the custom element that needs this JavaScript |
| 13-5 | load | An attribute that says when to start loading this JavaScript |
| 13-5 | visible | A setting to begin loading when the target comes near the visible area |
| 13-6 | Patcher | A small piece of JavaScript in the browser that moves the contents of a later `hermet-patch` to the spot marked by `data-island` |
| 13-7 | State | Information we hold to help decide what to do or show later |

### At the end of Volume 1

We started out tracing how a page about one book reaches us, following the browser as it asks, the server as it answers, and the browser as it puts the page together. By the end of the volume you can choose for yourself what kind of sheet to prepare, when and for whom to add a line, and where to start letting the browser rewrite what’s there.

Looking back, we went through three stages in this volume. In Chapters 2 through 4 we ran a site on our computer and learned how to publish it on the internet. In Chapters 5 through 9 we put data into HTML, made a list and pages for individual books, styled them, and learned how to make pages ahead of time during a build. In Chapters 10 through 13 we chose when, where, and for whom to make that HTML.

We’ve seen four moments when we can make HTML. At build time (Chapter 9), when the first request arrives (Chapter 10 and 13-1), on every request (Chapter 11 and 13-2), and on a press in the browser (Chapter 12 and 13-3). Our answers to the three questions guided the choice. Now we can answer the question we promised to take up in this volume, “How much of a product page can we share?” We can share whatever can be the same for everyone. For things that change with the visitor or the request, we leave a spot in the shared HTML and deliver them there later. We let the browser handle what changes as someone works on the screen.

### On to the next chapter

Every page we made in this volume traveled in one direction, from the bookstore to the customer’s screen. When the organizer in 13-7 wanted to ask “Please remember this much,” we still had no route for passing the quantities they’d chosen on their screen to the bookstore.

Let’s go back to Hidamari Books. A customer checking the business hours glances down at the very bottom of the page. It looks as though there’s one thing they’d like to ask Aki about the reading group announcement.

“What time does the reading group start?”

That short line is nowhere on the page the bookstore prepared at the start. Those are the customer’s own words. In Volume 2 we’ll turn things around and start by getting the customer’s words from their browser to Aki at the bookstore. We’ll start the new volume with a new project, so this is where we’ll leave `clicks`.

Next up — Chapter 14 — Your first form
