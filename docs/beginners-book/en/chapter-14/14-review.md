## Chapter 14 review — Where are the words you wrote?

“What time does the reading group start?”

That’s Hinata’s short question. When the form first opened, the question field had nothing in it. When Hinata forgot to write a name, those words stayed in the same field. Once the store accepted the form, all we saw on the screen was a brief acknowledgment.

Where was the question at each point? This time, let’s trace it from the bookstore’s end.

### Prepare the first slip

The first thing to reach the store was `GET /contact`. The `contact::load` we registered with `Page::at` prepares a blank form we can give to anyone. However many customers Aki welcomes, that form never contains Hinata’s question.

Then Hinata typed in a field. Hinata could read the question right there on the screen. Aki’s side could receive it only once Hinata clicked Send and `POST /contact` arrived.

### Why the same question arrived twice

The first time, Hinata sent the question with the name blank. The `contact::receive` we registered with `Form::at` read the submission and found the name empty. So we sent back a form with a 422. By putting the question we’d just received on the form we were making, we saved Hinata the work of writing it again.

The second time, all Hinata added was a name. But when Hinata clicked Send, there was text in both the name field and the question field. The browser delivered both values in the fields at that moment. So `receive` had no need to put the question away somewhere and go back for it the second time.

We want `receive` to get the same question both times here. If we counted every arrival at the store as an accepted inquiry, we’d already be one over.

### Trace the steps to check what happened

The second time, both fields had text. The function `receive` gave the browser its next destination, and the browser asked for `GET /thanks`. Neither Hinata’s name nor the question accompanied this request. When we reloaded that page, the request that came to the store was again a `GET` to open the acknowledgment.

What the store checked this time was that both fields contained text besides whitespace. We haven’t recorded the question or emailed Aki yet. If you can explain in your own words just how far the form now gets when we accept input, you’ve done the work of this chapter.

### Check your understanding

1. You can open `/contact` in the browser. You get a 405 only when you click Send. Where in the manifest would you start looking?
2. You change “Name” on the page to “What should we call you?” Do you also need to rewrite `form.get("name")`?
3. How does the answer to `form.get("message")` differ between an empty question field and a field that didn’t arrive at all?
4. Someone sends “Hinata” for the name and only a full-width space for the question. Will execution go inside the `if` in `receive`? Which page will you use for the reply?
5. To keep the name on the form returned with a 422, would you change `load` or `receive`?
6. You correct the name, send the form, and reload at `/thanks`. Are you asking for the same job as clicking Send again?

### Answers and explanations

#### 1 A 405 only on submission

`Page::at` handles opening the form to read it. Compare the HTML `action` with `Form::at` and see whether it’s set up to take submissions at the same `/contact`.

#### 2 A friendlier label

As long as `name="name"` stays the same, the receiving code needs no change. The words for people to read and the name for retrieving a value can be different.

#### 3 Two kinds of blank

A blank field gives `Some("")`. A missing field gives `None`. At this store we chose to treat both as empty strings after `unwrap_or("")`.

#### 4 A question that’s all whitespace

Removing the whitespace leaves an empty question, so we go inside the `if`. We make a form with instructions for correcting it and return it with a 422.

#### 5 Which function prepared the form?

Change `receive`, the one that got the values from this person. We’ll also use `load` for the next person who wants a fresh form.

#### 6 Rereading after acceptance

The submit button requests `POST /contact`. Once the store accepted the form, a 303 took us to a different page, so reloading requests `GET /thanks`.

### Key terms

#### Build the form in HTML

| First seen | Term | What to remember |
|---|---|---|
| 14-1 | Form | A way to send the values entered in fields together |
| 14-1 | Field | A place where a customer can enter text or other input |
| 14-1 | input | Here, a tag for a single line of text input |
| 14-1 | textarea | A tag for a field that can hold several lines of text |
| 14-1 | label | A tag that connects instructions about what to write to the field |
| 14-1 | name | The attribute that identifies a field by name when sent |
| 14-2 | method | The attribute that specifies the HTTP method for submitting the form |
| 14-2 | action | The attribute that specifies where to send the form |
| 14-2 | Submit button | A button with type set to submit that sends the form when clicked |
| 14-7 | value | Here, the attribute that sets the initial text of a single-line field |

#### Send with HTTP and read the result

| First seen | Term | What to remember |
|---|---|---|
| 14-2 | HTTP method | Says what job you’re asking the other end to do over HTTP |
| 14-2 | POST | The HTTP method asking the recipient to take and process what you send |
| 14-2 | Request body | The part of a request that carries the content you’re sending |
| 14-2 | 405 | The requested HTTP method isn’t accepted at this location |
| 14-3 | 400 | The server judged the request faulty and couldn’t process it |
| 14-6 | Redirect | A way to direct the browser to another location |
| 14-6 | 303 | After POST, this can direct the browser to fetch a specified location with GET |
| 14-6 | Location | The response header that tells the browser where to go next |
| 14-7 | 422 | The format was readable, but the contents prevented the requested work |

#### Receive and respond in Hermet

| First seen | Term | What to remember |
|---|---|---|
| 14-3 | Handler | A function that receives a request, processes it, and returns an answer |
| 14-3 | Form::at | A function that pairs a path for accepting form POSTs with a handler |
| 14-3 | Deps | The type for getting the capabilities needed for work on the server |
| 14-3 | FormData | The type that holds the field names and values from a form |
| 14-3 | Redirect | The type for telling the browser where to go after accepting input |
| 14-3 | Reject | The type for telling Hermet why a request was turned down |
| 14-6 | LocalUrl | Holds a value checked for the right form for a destination on the same site |
| 14-7 | InvalidPage | The type for a page sent in a form response so the customer can make corrections |
| 14-7 | Reject::Invalid | Declines the submission because of invalid input and includes a page |

#### Read values and check conditions in Rust

| First seen | Term | What to remember |
|---|---|---|
| 14-4 | get | Asks FormData for the first value under a given name |
| 14-4 | Empty string | A string with no characters |
| 14-4 | unwrap_or | Uses the value inside an Option if present, or a specified substitute otherwise |
| 14-5 | is_empty | Asks whether a string or Vec is empty and returns true if so |
| 14-5 | trim | Borrows the part of a string left after removing whitespace from both ends |
| 14-5 | Or | Two vertical bars make the whole expression true if at least one side is true |
| 14-6 | expect | Takes the value from an Option if present, or stops execution with a specified message |

### On to the next chapter

Hinata’s submission had a name and the words of a question. It met every rule we set for the bookstore in this chapter.

But remember the exchange at the counter at the beginning of 14-1. When Aki heard the same question, there was a quick follow-up before answering. At the counter, Aki can ask someone to add a few words on the spot. Someone writing alone at a screen doesn’t have anyone there to ask. The bookstore program can check only whether the fields contain text. Only the writer can judge whether those words get the point across.

Given time to reread a finished message through the reader’s eyes before sending, you might think of something to add. In the next chapter, let’s give the form we’ve just built a place where the writer can check the contents before sending.

Next up — Chapter 15 — Building a form that’s easy to use
