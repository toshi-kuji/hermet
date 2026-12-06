//! Parts of pages.

/// The hidden field `next` of the sign-in form: where to go after signing in. The page is the same for everyone, so the
/// field's script reads the query (`?next=`) in the browser. `next` is the value the server already has: empty on the
/// page as first shown, and on the page shown again (422) the same-site path the form sent.
pub struct NextField {
    pub next: String,
}
hermet::template!(NextField, "components/next_field.html");
