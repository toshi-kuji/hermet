## Chapter 15 review — How far did the question get?

At what point could Aki read Hinata’s “What time does the reading group start?” With a paper form at the store, we could tell by looking to see whether the writer still had it in hand or had already put it on the counter. Where should we look on a website?

The practice form we built in this chapter sends no email to Aki. The store has no ledger for keeping questions either. What we did see, from several angles, was when the words passed to our local server.

### Two times the name stayed in place

The first was when Hinata forgot “morning” and clicked Go back and edit. We closed the dialog and moved focus to the question field. There was still “Hinata” under Name. Only the screen in front had gone away. We were looking at the very same field Hinata had typed in.

The second was when Hinata sent a question containing only spaces. The store’s program found that the question was empty after trimming whitespace from both ends. It wrote the reason on a form for corrections, filled it with the words it had received from Hinata, and sent it back with a 422. Once again the name was “Hinata.” This time it was in a field on a newly returned page.

We could read “Hinata” just the same both times, but the second time the browser had already passed the name to the server. We can’t conclude, “The name’s still there, so it can’t have gone out.”

### What the words on the screen can tell us

Everything up through clicking the button marked “Review message” and reading the words you wrote was the work of your own browser. When you clicked Send message, you saw “Sending” and waited for the store’s response. Remember that we held off on writing “Form accepted” until we heard from the store.

Even after reaching the “Form accepted” page successfully, all we could verify was that we’d reached the destination the local practice form sent us to. We can’t say that Aki read the question or that anyone can go back and read it later. Getting someone at the store to actually read it will take another step.

### Check your understanding

1. The HTML for the name field started with `value=""`. When you type “Hinata” and review the message, why does the review screen say “Hinata”?
2. When you choose Go back and edit on the review screen, your earlier question is still there. What did we copy back from the dialog, and where did we put it?
3. Where do we first notice a missing question when you type no characters at all? What if you enter three ordinary spaces? In each case, has the question already reached the server once by then?
4. What work begins if you press Enter just after opening the review screen? What if you move forward one step with Tab first?
5. We’ve disabled the send button on the review screen. Can we say we’ll accept only one submission even if the same person sends from another tab?
6. A question sent from the bookstore page got a 303. Sent from the practice page on another port, it got a 403. The name and question were identical. Where in the store did the difference arise?
7. Suppose that during “Sending” we disabled only Send message and left Go back and edit available. What would happen on Hinata’s screen after getting tired of waiting and clicking Go back and edit?

### Answers and explanations

1. The HTML attribute supplies the initial text. When we opened the review screen, we read the current value of the field with JavaScript’s `.value` and displayed it with `textContent`.
2. We wrote nothing back. We moved focus to the question field that was still there behind the dialog. Next time someone wants to review, we’ll copy from that field to the review screen again.
3. With an empty field, the browser sees `required` and stops before displaying the review screen. We haven’t sent the question yet. With spaces alone the review screen opens. If we choose to send, the server checks after removing whitespace with `trim` and returns a 422. This one reached the server.
4. Go back and edit is selected first. Press Enter and the dialog closes so you can make corrections in the question field. Tab forward once and you’re on Send message. Press Enter there and submission begins. Check which button has focus before acting.
5. The button in another tab is separate from the one we changed here. Even a 303 to handle reloading after completion can’t prevent separate submissions. For work we absolutely must take on only once, the receiving end needs a way to recognize the same job.
6. In this case it was the Gate. From the information the browser reported about the starting point, the Gate determined that the submission didn’t come from a page on the same origin. That happened before `receive` checked the name and question.
7. Closing the review screen would let Hinata get back to the fields, but the question would already be on its way to the store. Any changes made there wouldn’t reach it. And with the “Sending” state still set, clicking Review message would hit the very first check and nothing would happen. That’s why in 15-4 we disabled both buttons while sending and immediately reopened the dialog even if someone closed it with Esc.

### Key terms

| First seen | Term | What to remember |
|---|---|---|
| 15-1 | Dialog | A small screen that opens in front of the current one |
| 15-1 | `<pre>` | A tag that displays text with spaces and line breaks preserved |
| 15-2 | submit event | Fires when a form is about to submit |
| 15-2 | open | Indicates whether a dialog is open |
| 15-2 | preventDefault | Asks the browser to skip its usual action for this event |
| 15-2 | value in JavaScript | Where you read or write the current value of a field |
| 15-2 | showModal | Opens a dialog in front and prevents interaction with the page behind |
| 15-3 | close | The method that closes a dialog |
| 15-3 | Focus | Where the next input from the keyboard goes |
| 15-3 | focus | The method that moves focus to a specified place |
| 15-4 | Duplicate submission | Sending the same contents more than once when you meant to send them once |
| 15-4 | Attribute selector | Selects elements by the presence or value of an attribute |
| 15-4 | disabled | Indicates whether a button or other control is unavailable |
| 15-4 | close event | Arrives after a dialog closes |
| 15-4 | window | Corresponds to the browser window or tab displaying the current page |
| 15-4 | pageshow | Fires when a page appears or reappears from history |
| 15-4 | persisted | On pageshow, true only when the page came back intact from history |
| 15-5 | required | Asks the browser to check for a value before allowing submission |
| 15-6 | Tab order | The route focus takes as you press Tab |
| 15-6 | autofocus | Here, tells the browser where to put focus when the dialog opens |
| 15-6 | id | A marker pointing to one element on the same page |
| 15-6 | aria-labelledby | Gives something a name using the words at the specified marker |
| 15-6 | white-space | Specifies how to handle whitespace, line breaks, and wrapping |
| 15-6 | overflow-wrap | Specifies how to wrap an unbroken stretch of text that might overflow |
| 15-7 | CSRF | An attack where another site triggers an unintended request from the user’s browser |
| 15-7 | URL’s origin | A combination of scheme, hostname, and port number |
| 15-7 | Same origin | All three match, the scheme, hostname, and port number |
| 15-7 | 403 | Status code indicating the server didn’t allow a request |
| 15-7 | Request header | An item of information sent with a request, separate from the body |
| 15-7 | Sec-Fetch-Site | How the browser reports the relationship between the starting point and the destination |
| 15-7 | same-site | A value indicating the two belong to the same group, defined more broadly than an origin |
| 15-7 | cross-site | A value indicating a request came from another site |
| 15-7 | Origin | Here, the header reporting the origin of the page that started the submission |

### On to the next chapter

The form in this chapter was for getting the words you wrote to the store once. While you were writing, we kept the words in the browser. Only at the point when you decided to send did we pass them along by POST.

At Aki’s counter, though, people come with another kind of request too. A customer with a hazy memory of a title wants help finding a book using only the words they remember. Give Aki one word and they can look through the titles on the shelf and find it.

To do this on a screen, we’ll have to ask the bookstore each time we search. It’s the store that knows which books are on the shelf. Yet it’d be a nuisance to fetch the whole page again every time we added a letter and searched again. Can we leave the words we typed right where they are and replace just the part showing the books we found?

Next up — Chapter 16 — Building a web API
