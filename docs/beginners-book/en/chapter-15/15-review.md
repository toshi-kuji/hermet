## Chapter 15 review — How far did the question get?

At what point did Hinata’s “What time does the reading group start?” move from the browser to the server? Although the practice form in this chapter sends no email and saves no records, building the review dialog, validation, and CSRF checks clarifies the exact boundary where input reaches the server.

### Distinguishing two cases where input values remain

Even when “Hinata” remains visible in the Name field, whether the data has already been sent to the server differs by case:

- **Closing the dialog with Go back and edit**: No network request occurred. The original input elements remained on the page and focus simply returned to `textarea`.
- **Submitting a whitespace-only message and receiving 422**: `POST /contact` already sent both the name and the spaces to the server. Server-side validation rejected the request and returned fresh HTML with HTTP 422 pre-filled with the submitted values.

Seeing text still in a field does not prove it was never sent; always distinguish UI state from network traffic.

### Boundary between UI state and server processing

Everything up to clicking Review message and displaying the review dialog runs inside the browser. Clicking Send message updates the label to “Sending” rather than prematurely claiming success before the server responds.

Even after a 303 redirect to `/thanks` (“Form accepted”), this practice app neither persists the inquiry nor sends email. Production apps require server-side storage or notification logic after acceptance.

### Check your understanding

1. The HTML name field starts with `value=""`. Why does the review dialog display “Hinata” after you type it?
2. When you click Go back and edit, your previous message is still in the form. What did the script copy back from the dialog?
3. When Message is empty versus when it contains three spaces, where is each error caught, and does either reach the server?
4. What happens if you press Enter right after opening the review dialog versus pressing Tab once and then Enter?
5. Because the send button is disabled while sending, does that guarantee the server accepts only one submission if the same user submits from two tabs?
6. Submitting the same values returned 303 from the bookstore page and 403 from the practice page on another port. Where on the server did the paths diverge?
7. If you disabled only Send message during submission and left Go back and edit enabled, what would happen if the user clicked Go back and edit while waiting?

### Answers and explanations

1. The HTML `value` attribute sets only the initial text. Opening the review dialog reads the current input via JavaScript’s `.value` property and writes it to `textContent`.
2. Nothing is copied back. The script closes the dialog and focuses the existing `textarea`; reopening the dialog re-reads `.value`.
3. An empty field is stopped by browser `required` validation before `submit` fires, so nothing is sent. Three spaces pass `required` and send `POST /contact`, which the server rejects with 422 after `trim`.
4. `autofocus` places initial focus on Go back and edit, so Enter immediately closes the dialog and focuses `textarea`. Pressing Tab once moves focus to Send message, where Enter submits the form.
5. No. Each tab has independent button state, and a 303 redirect does not prevent separate POSTs. Strict once-only processing requires server-side deduplication.
6. Hermet’s Gate. It inspected browser request headers such as `Sec-Fetch-Site`, determined the request was not same-origin, and returned 403 before invoking `receive`.
7. The dialog would close and return to the fields, but the in-flight POST would still continue without any edits. Because `send.disabled` remains `true`, clicking Review message afterward would hit the first branch and do nothing. That is why 15-4 disables both buttons and reopens the dialog on `close` while sending.

### Key terms

| First seen | Term | What to remember |
|---|---|---|
| 15-1 | Dialog | A small screen that opens in front of the current one |
| 15-1 | `<pre>` | A tag that displays text with spaces and line breaks preserved |
| 15-2 | submit event | Fires when a form is about to submit |
| 15-2 | open | Property indicating whether a dialog is open |
| 15-2 | preventDefault | Cancels the browser’s default action for the event |
| 15-2 | value in JavaScript | Property for reading or writing a field’s current value |
| 15-2 | showModal | Opens a dialog as a modal and blocks interaction with the page behind |
| 15-3 | close | Method that closes a dialog |
| 15-3 | Focus | State indicating which element receives keyboard input |
| 15-3 | focus | Method that moves focus to a specified element |
| 15-4 | Duplicate submission | Sending the same contents two or more times when only one was intended |
| 15-4 | Attribute selector | Selector matching elements by attribute presence or value |
| 15-4 | disabled | Property indicating whether a control is disabled |
| 15-4 | close event | Event fired after a dialog closes |
| 15-4 | window | Object representing the browser window or tab displaying the page |
| 15-4 | pageshow | Event fired when a page loads or is restored from history |
| 15-4 | persisted | On pageshow, true only when restored intact from history cache |
| 15-5 | required | Attribute instructing the browser to reject empty submission |
| 15-6 | Tab order | Sequence in which focus moves when pressing Tab |
| 15-6 | autofocus | Attribute specifying which element receives initial focus when a dialog opens |
| 15-6 | id | Attribute uniquely identifying an element within a page |
| 15-6 | aria-labelledby | Attribute naming an element using text from another element’s `id` |
| 15-6 | white-space | CSS property controlling whitespace, line breaks, and wrapping |
| 15-6 | overflow-wrap | CSS property controlling how long unbroken strings wrap |
| 15-7 | CSRF | Attack where another site triggers an unintended request from the user’s browser |
| 15-7 | URL’s origin | Combination of scheme, hostname, and port number |
| 15-7 | Same origin | All three origin components (scheme, hostname, port) match |
| 15-7 | 403 | Status code indicating the server forbade the request |
| 15-7 | Request header | Metadata sent with a request separately from the body |
| 15-7 | Sec-Fetch-Site | Header reporting the relationship between request initiator and target |
| 15-7 | same-site | Value indicating a broader site match than same-origin |
| 15-7 | cross-site | Value indicating a request originated from a different site |
| 15-7 | Origin | Request header reporting the origin of the initiating page |

### On to the next chapter

In this chapter, you kept drafting and reviewing inside the browser and sent a single POST request only upon confirmation.

In the next chapter, you will build a book search feature for Hidamari Books. Rather than reloading the entire HTML page on every query, you will expose a JSON web API and use `fetch` to update only the search results safely.

Next up — Chapter 16 — Building a web API
