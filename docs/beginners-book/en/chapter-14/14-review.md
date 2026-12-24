## Chapter 14 review — Where are the words you wrote?

“What time does the reading group start?”

Where does Hinata’s question live at each step—initial page load, validation error, resubmission, and completion? Here we trace the request flow and data lifecycle from the server’s side.

### Initial form rendering on GET /contact and submission via POST /contact

The first request reaching the server is `GET /contact`. The `contact::load` handler registered with `Page::at` returns a blank form HTML that can be served to any visitor.

While the user types a question into the field, that text exists only in the browser. The server receives the input only when the user clicks Send and sends `POST /contact`.

### Why validation errors (422) and resubmission send the same value twice

On the first `POST /contact` with an empty name, `contact::receive` (registered with `Form::at`) detects the missing name and returns HTTP `422` with the submitted question embedded in the response HTML. Including the question in the `422` response saves the user from retyping it.

On the second submission, the user adds only the name, yet the browser submits the current values of both fields together. As a result, `receive` does not need to store the question on the server between requests.

Because both requests arrive at `receive` with the same question, counting raw `POST /contact` arrivals as accepted inquiries would overcount whenever a validation error occurs.

### Transition to GET /thanks via 303 redirect and scope of this chapter

When the second `POST /contact` contains non-whitespace text in both fields, `receive` returns a `303` redirect, and the browser requests `GET /thanks`. Neither the name nor the question is attached to that `GET` request, so reloading `/thanks` repeats `GET /thanks` rather than resending `POST /contact`.

| Stage | HTTP request | Server behavior | Where the question text lives |
|---|---|---|---|
| Initial load | `GET /contact` | `contact::load` returns blank form HTML (200) | Does not exist yet |
| Typing | None | None | Browser field only |
| First submit (name blank) | `POST /contact` | `contact::receive` detects invalid input and returns form with question pre-filled (422) | Request body → 422 response HTML |
| Second submit (name filled) | `POST /contact` | `contact::receive` accepts input and redirects to `/thanks` (303) | Request body |
| Acknowledgment / reload | `GET /thanks` | Returns acknowledgment page (200) | Not included in request |

This chapter verifies only that both fields contain non-whitespace text and handles the `422` and `303` responses; it does not yet persist inquiries or send email. Being able to trace which request carries the input to the server and which response returns it to the screen is the goal of this chapter.

### Check your understanding

1. `/contact` opens in the browser, but clicking Send returns `405`. Where in the manifest do you start investigating?
2. You change the visible label “Name” to “What should we call you?” Do you also need to change `form.get("name")`?
3. How does the return value of `form.get("message")` differ between an empty question field and a request where the field is missing entirely?
4. If someone submits “Hinata” for the name and only a full-width space for the question, does execution enter the `if` branch in `receive`? Which page is returned in the response?
5. To preserve the submitted name in the `422` form HTML, do you modify `load` or `receive`?
6. After fixing the name, submitting, and reloading `/thanks`, is the HTTP request the same as clicking Send again?

### Answers and explanations

#### 1 Why 405 occurs only on submission

`Page::at` handles `GET` requests for displaying the page. Check whether `Form::at` is registered for `POST` at the same `/contact` path specified in the HTML `action` attribute.

#### 2 Independence of label text and the name attribute

As long as `name="name"` remains unchanged, `form.get("name")` on the server needs no change. The visible label text and the `name` attribute used as the submission key are independent.

#### 3 Difference between an empty field (Some("")) and a missing field (None)

An empty field returns `Some("")`, whereas a missing field returns `None`. In this chapter we used `unwrap_or("")` to normalize both to the empty string `""`.

#### 4 Validation and response for whitespace-only input

`trim()` removes the full-width space and leaves an empty string, so execution enters the `if` branch. The handler builds the form HTML with correction instructions and returns it with HTTP `422`.

#### 5 Which handler restores values in a 422 response

Modify `receive`, which received the submitted values. Leave `load` unchanged because it serves a blank form to new visitors.

#### 6 HTTP request sent when reloading /thanks

No. Clicking Send issues `POST /contact`, whereas accepting the form redirected the browser via `303`, so reloading `/thanks` sends `GET /thanks`.

### Key terms

#### Building forms in HTML

| First seen | Term | What to remember |
|---|---|---|
| 14-1 | Form | A container that sends values entered in fields together |
| 14-1 | Field | An input control where a user enters text or other values |
| 14-1 | input | Here, a tag for a single-line text field |
| 14-1 | textarea | A tag for a multi-line text field |
| 14-1 | label | A tag that associates descriptive text with an input field |
| 14-1 | name | Attribute specifying the key name used to identify a field on submission |
| 14-2 | method | Attribute specifying the HTTP method used to submit the form |
| 14-2 | action | Attribute specifying the submission destination URL |
| 14-2 | Submit button | A button with `type="submit"` that submits the form when clicked |
| 14-7 | value | Here, the attribute setting the initial text of a single-line field |

#### Sending requests and reading responses over HTTP

| First seen | Term | What to remember |
|---|---|---|
| 14-2 | HTTP method | Indicates what action the request asks the server to perform |
| 14-2 | POST | HTTP method asking the server to receive and process submitted content |
| 14-2 | Request body | The payload section of an HTTP request carrying submitted data |
| 14-2 | 405 | Status code indicating the requested HTTP method is not allowed at that path |
| 14-3 | 400 | Status code indicating the request was malformed and could not be processed |
| 14-6 | Redirect | Mechanism directing the browser to navigate to another URL |
| 14-6 | 303 | Status code directing the browser to fetch the target URL with `GET` after a `POST` |
| 14-6 | Location | Response header specifying the redirect target URL |
| 14-7 | 422 | Status code indicating the request syntax was valid, but its content failed validation |

#### Receiving and responding in Hermet

| First seen | Term | What to remember |
|---|---|---|
| 14-3 | Handler | A function that receives a request, processes it, and returns a response |
| 14-3 | Form::at | Function pairing a `POST` path with a form handler |
| 14-3 | `context::Form` | Type of the context that a form handler receives |
| 14-3 | FormData | Type holding field names and values submitted from a form |
| 14-3 | Redirect | Type telling the browser where to navigate after accepting input |
| 14-3 | Reject | Type informing Hermet why a submission was rejected |
| 14-6 | LocalUrl | Type holding a validated destination path within the same site |
| 14-7 | InvalidPage | Page type returned in a form error response for re-entry |
| 14-7 | Reject::Invalid | Rejection variant that returns a page alongside invalid-input status |

#### Reading values and checking conditions in Rust

| First seen | Term | What to remember |
|---|---|---|
| 14-4 | get | Method retrieving the first value for a given field name from `FormData` |
| 14-4 | Empty string | A string containing zero characters |
| 14-4 | unwrap_or | Method returning the inner value of an `Option`, or a fallback value if `None` |
| 14-5 | is_empty | Method returning `true` when a string or `Vec` is empty |
| 14-5 | trim | Method returning a string slice with leading and trailing whitespace removed |
| 14-5 | Or | The `||` operator, evaluating to `true` if at least one operand is `true` |
| 14-6 | expect | Method extracting the value from an `Option`, or panicking with a specified message |

### On to the next chapter

In this chapter, you implemented the core form-handling flow: receiving `POST /contact`, validating non-whitespace fields, restoring input on `422`, and redirecting via `303`.

However, the server can verify only that fields are non-empty; only the writer can judge whether the message itself is complete. In the next chapter, you will add an in-browser confirmation dialog before submission, along with protections against duplicate submissions and CSRF.

Next up — Chapter 15 — Building a form that’s easy to use
