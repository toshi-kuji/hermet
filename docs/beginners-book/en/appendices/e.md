## Appendix E — HTTP status codes

When you spot a number in DevTools, read the method and URL on the same request. Was that `200` on the row that opened your account page? Or was it on the row that opened the sign-in page?

Here are the codes we encountered at Hidamari Books, in numerical order. The names beside the three-digit numbers are the registered names. The wording on your screen may differ, or you might see just the number.

### Look up a code

| Code | Registered name | What the response means | At the bookstore |
|---|---|---|---|
| `200` | OK | The request succeeded. | We found the first book and received its product page (1-1, 7-8). |
| `302` | Found | Go somewhere else this time. | We were sent to sign in before we could open a members-only page (26-6, 37-4). |
| `303` | See Other | Go and look at the destination given. | After a form POST, we fetched the thank-you page with GET (14-6). |
| `400` | Bad Request | The server found a problem with the request and declined it. | While we were still building the contact form, the handler turned down every question it received (14-3). |
| `401` | Unauthorized | The server couldn’t verify the identity required for this request. | A guest visited the staff page after we removed the redirect to sign in (26-6). |
| `403` | Forbidden | The server understood the request and refused to allow it. | A regular member visited the staff page (26-6). A form submission can also come from an origin we don’t accept (15-7). |
| `404` | Not Found | The requested page, file, or other item couldn’t be found. | No book matched, or there was no page for that path (1-1, 7-8). |
| `405` | Method Not Allowed | That location doesn’t accept that method. | We could open `/contact`, but nothing was ready to handle a POST there yet (14-2). |
| `422` | Unprocessable Content | The server could read the format but couldn’t process the contents. | We left the question blank and got back a page where we could see why and fix it (14-7). |
| `429` | Too Many Requests | Too many requests have come in to accept this one. | We reached the limit set for submissions (17-7, 25-7). |
| `500` | Internal Server Error | A problem on the server kept it from continuing. | We misspelled the name used to get the book number (7-8), couldn’t request a notification (17-4, 17-6), or ran into trouble writing to the database (35-8). |
| `503` | Service Unavailable | The server is temporarily unable to do the work needed to answer the request. | Our bookstore never returned this one. We considered it when we couldn’t request a notification and chose 500 (17-4). |

Later in this appendix you’ll find three more codes. We’ll look at `101` for switching protocols, `301` for a permanent move, and `304` for checking a cached copy.

### Nothing where you expected a number

With a `404`, communication succeeded. You received a response saying “Not Found.” Sometimes a server uses this code to avoid revealing whether something exists. If you couldn’t connect in the first place and never received an HTTP response, there’s no three-digit number from the bookstore to read.

| What you see | What to check first | Where to look next |
| --- | --- | --- |
| The row you want is missing from `Network`. | Did you start recording before you took the action? Have you switched the list back to `All`? | Start with how much of the activity you’re seeing (37-4). |
| You can’t connect to the server. | Is `hermet dev` running locally? Compare the URL after `Ready:` with the one you opened. | Include the scheme, hostname, and port in your comparison (2-7, 2-8). |
| There’s no `HTTP/` line in the output from `curl -i`, just one line starting with `curl: (7) Failed to connect`. | You haven’t received an HTTP response. Check the port you’re connecting to and whether the server is running. | The `(7)` is curl’s own error number. HTTP status codes come from a response. |
| You see `404`. | Which URL got this response? Does the path match the page you registered? | Check that you reached the intended server, then find out where the lookup failed. |

Suppose you’re running two sample projects on different ports on the same computer. A page you built in one will be missing if you look for it in the other. A `404` alone can’t tell you whether your request reached the bookstore you meant to visit. Check the beginning of the URL too, especially if you’ve left yesterday’s tab open and moved on to a new chapter.

### One click, two codes

```text
Opening a member’s page (37-4)

    GET   /account                  302   Go to sign-in
    GET   /login?next=/account      200   Sign-in page

Submitting a question (14-6)

    POST  /contact                  303   Go to the thank-you page
    GET   /thanks                   200   Thank-you page
```

Figure E-1  Both end in 200. Look one row up to see the first request.

The `Location` on the initial `302` or `303` tells you where to go next. The browser makes a second request to that destination, so there are two responses. In the `Network` panel in DevTools, select the first row and then the next one. Look under `Headers` for the `Status Code` on each.

A `302` alone doesn’t tell you someone signed in. A `303` alone doesn’t tell you a save succeeded, either. Check the destination and, when it matters, see what the bookstore actually recorded.

#### When you lose track of the two rows in the browser

Let’s retrace the recording from Section 37-4. By the time you open `/account` while signed out and look up at the address bar, it already says `/login?next=/account`. Reload now and all you’ll reopen is the sign-in page. To see the earlier `302` again, start recording in `Network` and go back to the address you originally entered, `/account`.

| Where to look in DevTools | What to find in this example | What it tells you |
| --- | --- | --- |
| `Headers` → `General` on the `account` row | `Request Method` is `GET` and `Status Code` is `302`. | The request for the member’s page got a redirect. |
| `Response headers` on the same row | `Location` is `/login?next=/account`. | This is where we were asked to go. |
| The `login?next=/account` row | A `GET` with a `200` | We fetched the sign-in page we were sent to. |

Loading CSS and images along with a page adds more rows to the list. If you can’t spot the destination on the very next row, use the path and query string from `Location` to find it. If you’re asking someone to look at your recording, copy down only the fields you need so you don’t accidentally include cookies or sign-in codes.

#### When you see just one status line in `curl`

In Section 40-6, we opened three paths once each with `curl` in place of the browser. These were the three commands.

```sh
curl -i http://127.0.0.1:8840/accounts
curl -i http://127.0.0.1:8840/account
curl -i http://127.0.0.1:8840/login
```

The `-i` option shows response headers before the body. The very first line, starting with `HTTP/`, contains the status code. Here we’ve copied that number from each of the three runs and put it next to the path. We’ve left off the common scheme, hostname, and port so it’s easier to compare the ends of the paths.

| Order we ran them in | Path | Code | What we saw |
| --- | --- | --- | --- |
| 1 | `/accounts` | `404` | No page at the address with an extra `s` at the end |
| 2 | `/account` | `302` | A redirect from the member’s page |
| 3 | `/login` | `200` | We opened the sign-in page ourselves. |

Used this way, `curl` doesn’t automatically follow the redirect on the second run. You can see a `Location` header below the `302` line without ever sending a request there. Compare the third URL with the destination in Figure E-1. Even the `?next=/account` is missing. Seeing two numbers in sequence doesn’t prove a browser followed a redirect. Before you compare codes, work out which actions actually belong together.

### Which codes should you compare?

| What’s happening | Codes to look for | What to check first |
|---|---|---|
| A book won’t open. | `404` and `500` | Check the registered path, the book number you looked up, and the name you used to get it. Did the search come up empty, or did we stop before we could search (7-8)? |
| A form won’t submit. | `405` and `400` | Did you register the method that receives the submission? Which response did the receiving function choose (14-2, 14-3)? |
| You can’t get past the input page. | `422` and `429` | Is there a field to fix, or do you need to wait (14-7, 17-7)? |
| You can’t open a members-only page. | `302`, `401`, and `403` | Is there a redirect to sign in? Whose identity was verified? Does that person have permission (26-6)? |
| Work stopped partway through. | `500` (also `503` on other sites) | How far did the store get? If a write or a send was involved, check the records and server logs before you try again (17-6, 35-8). |

### Where did Hermet choose the code?

If you can’t find a number in the exercise code, start with the return value of the function that builds the page or handles the form. Here’s what happened in our examples when we reached the lines in question. Look past `Ok` and `Err` to see exactly which function returned which value.

| Where to look | What to find in the code | Code and decision in this book |
| --- | --- | --- |
| 7-8, the product page’s `load` | `Ok(None)` | `404`. The search finished and no book had that number. |
| 7-8, the same `load` | A typo in the name passed to `require`, followed by `?` | `500`. We stopped while trying to get the number. |
| 14-3, the temporary `receive` | `Reject::BadRequest` | `400`. At this stage we turn down every submission. |
| 14-6, accepting a submission | `Redirect::to(next)` inside `Ok` | `303`. We specified the next page in `Location`. |
| 14-7, asking someone to revise a question | `Reject::Invalid` and `InvalidPage::in_layout` | `422`. We send back the input page with a reason. |
| 17-4, the notification request was turned down | `Reject::Internal` | `500`. The reason goes only to the server log. The browser gets one line, `Internal Server Error`. |
| A value we didn’t use | `Reject::Unavailable` | `503`. No reason is logged. We decided against this one for notification failures in 17-4. |

#### Two ways to get a `404`

In Section 7-8, both `/books/3` and `/books/1/2` give a `404`. The first got as far as looking for a book. The second path didn’t fit the pattern, so the function never got to search. If you’re unsure where to begin, split the path at each `/` and put the pieces alongside what you registered in `src/manifest.rs`.

Once the pattern matches, look at how you compared book numbers. In the exercise where we compared the `01` in `/books/01` as a string, it didn’t refer to the same book as `1`. When we misspelled the name used to get the number as `idd`, we got a `500` no matter how many books were on the shelf. In that case, compare the name in the path with the one passed to `require` before you add any books.

#### When the same form gives you `405`, `400`, and `422` in turn

In Chapter 14, all three appeared on the `POST /contact` row. Opening the form with `GET /contact` only tells you that you could fetch the input page. To see how the submission went, find the `POST` to the same path.

| Code you saw | What to check before repeating the action |
| --- | --- |
| `405` | In addition to the `GET` page, did you register a form to handle `POST` on the same path? |
| `400` | Are you still using the temporary handler from 14-3? Even a perfectly filled-out form gets the same code there. |
| `422` | Read the reason on the input page from 14-7. Is there anything left in both the name and question once you trim the whitespace? |

A `422` can bring back a very familiar-looking form. You’re still on the input page, waiting to correct something before the form can be accepted and you can move on. Even if you’ve confirmed a `303` followed by a `200`, you’ll need a separate record to tell you whether the notification was delivered.

#### Two places you might see a `403`

| Example | When we got a `403` | What to check again |
| --- | --- | --- |
| 15-7, `POST /contact` | The origin didn’t meet the requirements, so the Gate stopped the request before `receive`. | Did you submit from the form the bookstore provided? Rewriting the contents won’t change where they came from. |
| 26-6, `GET /staff` | A regular member opened the staff page. | Is that person allowed to see the page? Signing in again as a regular member leaves their role unchanged. |

For a guest in Section 26-6, we got a `302` with the sign-in redirect configured and a `401` when we removed it. When you investigate a `403`, start by checking whether the request opened a page or submitted a form. That helps you separate origin checks from permissions for individual people.

#### Should you try again after a `429` or `500`?

- `429`. In Section 17-7, we hit a limit by submitting questions in quick succession. Editing the question won’t reset the count. Follow the instructions on the form and wait a while.
- `500`. In Section 35-8, we tried a write that violated a database constraint, then read the table again to see what had happened. In another situation, the write might succeed and the next step, building the response, could fail. Check the records first so you don’t place an order or register twice.
- Another `500`. In Section 17-6, our settings didn’t match the local destination. However long you wait, trying again with those settings will stop you in the same place. We chose `500` over `503` in 17-4 to avoid suggesting that waiting would fix the problem. Compare the line starting with `Could not request notification:` in the server terminal with the settings you used in the exercise.
- `503`. Our bookstore never returned this code. On another site or service, it tells you that the server temporarily can’t respond. Trying again after a pause may help. For an action that sends or writes something, check what was recorded first, just as you would for a `500`.

### Three more codes you might see in a browser

These notes will help if you’re reading the HTTP specifications. You don’t need to reproduce these codes in the exercises.

#### 101 Switching Protocols

A **101** response tells you the server is switching to the requested protocol. One place you’ll see it is when opening a WebSocket connection over **HTTP/1.1**, one version of HTTP. The HTML for the reading group page comes in a separate response (31-2). Establishing the connection tells you nothing yet about whether someone at the other end read the line you sent.

#### 301 Moved Permanently

A **301** response announces a permanent move and asks you to keep using the destination URL in future. Suppose you decide to settle on `hidamari.example` out of the two names `www.hidamari.example` and `hidamari.example`. You could respond to a `GET` for a page at the first name with a `301` to the new URL. Look in `Location` for the destination.

| What you want to say about the URL | How to recognize it |
| --- | --- |
| Please use the new URL from now on. | A `301` and a destination. The move may be cached. |
| Please open the sign-in page first this time. | A `302` in our member page example. You might get a different response on your next visit. |
| We’d like search engines to use one URL to represent pages with the same content. | The canonical URL from 39-4. Putting it in the HTML alone won’t take a visitor to another page. |

#### 304 Not Modified

A **304** response to a cache check says there’s no need to send the stored content again. The browser can use the copy it has. You stay on the same page, unlike the redirects we saw with `302` and `303` (10-3).

A `304` for a cover image tells you nothing about whether the title or price on the same screen has changed. The cover and the product page have separate requests. Sometimes the browser can use a cached copy without sending a check at all. Other times it checks and gets a `304`.

### Look up a registered name

To find a code that isn’t listed here, see the [HTTP Status Code Registry](https://www.iana.org/assignments/http-status-codes). The `Value` column on the left gives the number. The `Description` next to it gives the registered name.
