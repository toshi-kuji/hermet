# examples/min-form

The smallest form site, the step after `hermet new`: a contact page, its form, and a thank-you page. Nothing is stored.

Try it: [hermet-min-form.zushi323.workers.dev](https://hermet-min-form.zushi323.workers.dev) (send the form and the browser goes to `/thanks` with a 303).

| File | What it is |
|---|---|
| `src/manifest.rs` | `/` and `/thanks` registered with `Page::at(path, load)` (`.until_deploy()`: they show only what is deployed), and `Form::at("/", contact::receive)` |
| `src/contact.rs` | The checks of the input (plain Rust, tested natively) and the handler: check, log that a message was accepted, 303 to `/thanks` |
| `src/pages/` | The two views and their HTML |
| `src/components/contact_form.html` | The form (`required`, `maxlength` 100 for the name and 2000 for the message), and a Client Island (`<x-contact-form>`) that adds a review step in the browser |
| `public/` | Files served under their own names, with no code: `/favicon.svg` (the pages link it; the build adds `img-src 'self'` to the CSP by itself), `/robots.txt`, `/.well-known/security.txt` |
| `src/global.css` | The site-wide styles, in Material Design 3 written as CSS: the baseline color scheme (light and dark), its type scale and shapes, a small top app bar, outlined text fields with a floating label, filled and outlined buttons, outlined cards. No Material library and no font files (Roboto where the device has it) |

## The review step (a Client Island)

With JS, the first submit (the button, now "Review", or Enter) does not send anything: the browser checks the fields
(spaces alone count as empty, as on the server), then shows what was typed for review, written with `textContent` (never
as HTML), and moves the focus to the review. "Edit" goes back to the fields as they were. "Send" submits the same form,
so the name and the message reach the server only then, and the server's checks below still apply. "Send" goes through
once: a double click, or Enter pressed again, is cancelled.

Back to the page from the browser's history (back-forward cache), the fields are shown again with what was typed, and the
buttons work again. Sending the same message again from `/thanks` takes "Review" and "Send", not one click; after a
failed request, nothing typed is lost. The script cannot tell those two cases apart (`pageshow` says only that the
page was shown again), so it shows neither "sent" nor an empty form.

Without JS the button reads "Send" and the form is sent directly, as before. Nothing on the server prevents a second POST
of the same form (nothing is stored to compare against): the guard against a double click is the browser's.

The JS is a public file (`.hermet/public/assets/contact_form.<hash>.js`), allowed by the page's CSP by its hash.

## What happens on a POST

1. Hermet checks that the POST comes from this site (its Origin) before the handler runs.
2. `contact::receive` reads the fields into `contact::ContactInput`, whose rules Hermet checks
   (`#[derive(hermet::FormInput)]`): both are required (spaces alone count as empty), the name is at most 100
   characters and the message at most 2000. The browser enforces the same through the form's HTML; input that gets past
   it is not accepted: the handler answers with the contact page itself, status 422, the fields holding what was sent and
   the reason under each field it is about (`Reject::Invalid`; `ContactFormView::of` builds the form from the
   `hermet::FormState`, and `components/field_error.html` is the site's one component for a reason). Nothing was saved, so
   there is nothing a reload could send twice, and the response is `private, no-store`.
3. On success it logs `contact form: a message was accepted` (not the name or the message) and answers with a 303 to
   `/thanks` (Post/Redirect/Get: reloading the thank-you page does not send the form again).

An input that is not accepted happens in normal use, not only with an edited page: a field of spaces alone passes the
browser's `required` and is refused by the server. With JS the review step catches it first (the same rule, in the
browser); without JS, or for anything only the server checks, the 422 page is what the visitor gets: the same page,
with a note above the fields, the reason under the field, the field marked `aria-invalid`, and everything typed still
there. The empty form and the refused one are one template (`components/contact_form.html`): the page's `load` renders
it with empty values, the handler with the input. (Until 2026-11-28 the answer was a bare 400, one line, "Bad Request":
a form could answer only with a redirect.)

## Build and test

```sh
cargo test --locked -p hermet-min-form   # the checks: blank and missing fields, over the limits, at the limits, valid input
hermet build                             # the Worker
sh ../../scripts/with-hermet-dev.sh 8791 / default python3 tests/refused.py   # the 422 answer and the files of public/, with curl (17 checks), on hermet dev
```

`tests/refused.py`: a name of spaces is answered 422 with the contact page (the same `<head>` as its GET, `private,
no-store`, the CSP), the note, the reason, the field marked, the message kept; markup and quotes typed into either field
come back as text; 2,001 characters come back whole with the reason; an accepted input is a 303; another site gets 403
before the input is looked at; the files of `public/` are served under their own names with `nosniff` and no long cache
(`/favicon.svg` with the SVG rule), and the page's CSP allows the icon. In Chromium by hand (2026-11-28, local): with JS off the 422 page shows the reason and
the text, and the form goes through once the name is fixed; with JS on, the review step runs on the 422 page too.

Deploy with `docs/ci-examples/deploy-min-form.yml` (manual; `hermet deploy --no-build`; the artifact carries the
public directory with the Client Island's JS), or `hermet deploy` from this folder (the Worker `hermet-min-form`; it
connects to no storage).

Checked on the deployed Worker (2026-11-28, curl and Chromium): `/` and `/thanks` 200; valid input 303 to `/thanks`
(a 2000-character message too); a name of spaces alone, or a 2001-character message, 400 (422 with the page since the build after it); a POST with another site's
Origin, or with `Sec-Fetch-Site: cross-site`, 403. A POST with neither header (a client that is not a browser) is
accepted, as Hermet does today: browsers always send an Origin with a POST. An empty field is stopped by the browser
itself (no request is sent).
