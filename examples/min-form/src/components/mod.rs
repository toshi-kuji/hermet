//! The Client Island of this site.

/// Client Island "x-contact-form": the contact form, with a review step added in the browser. The HTML and JS are in
/// contact_form.html; Rust holds only the view type. Its JS is a public file served from Static Assets.
///
/// Without JS the form is the plain form and is sent directly. With JS, the first submit (the button or Enter) shows what
/// was typed for review, written with `textContent`; "Edit" goes back to the fields as they were, and "Send" sends the same
/// form. Nothing reaches the server before "Send": the name and the message are sent only then, and the server's checks
/// (the Origin, the rules of `contact::ContactInput`) apply as before.
///
/// The same template is the empty form of the page (`ContactInput::blank()`) and the form shown again when the server
/// refuses the input (422, `contact::receive`): then the fields hold what was sent, and each reason is under the field
/// it is about. Both are a `hermet::FormState`, so the view is built one way.
pub struct ContactFormView {
    name: String,
    message: String,
    name_invalid: &'static str,
    message_invalid: &'static str,
    /// The IDs of each field and of its hint, from the form's state: a page that shows this form twice gives each
    /// place a name (`state.with_id`), and no ID is on the page twice
    name_id: String,
    message_id: String,
    name_hint_id: String,
    message_hint_id: String,
    /// The IDs each field's aria-describedby names: its hint, and its reason when it has one
    name_described_by: String,
    message_described_by: String,
    /// "Not sent yet", above the fields, when the input was refused
    notice: hermet::Markup,
    name_error: hermet::Markup,
    message_error: hermet::Markup,
}
hermet::template!(ContactFormView, "components/contact_form.html");

struct Notice;
hermet::template!(Notice, "components/contact_form/notice.html");

/// The reason under a field: the one component of this site for it, used by every form. `id` is the ID Hermet gives the
/// reason (`name-error`), which the field's aria-describedby names
pub struct FieldError {
    pub id: String,
    pub message: String,
}
hermet::template!(FieldError, "components/field_error.html");

impl ContactFormView {
    /// The form as `state` has it: empty for `ContactInput::blank()`, or with what was sent and the reasons
    pub fn of(state: &hermet::FormState) -> Self {
        use hermet::Markup;
        let error = |id, message| FieldError { id, message };
        ContactFormView {
            name: state.value("name"),
            message: state.value("message"),
            name_invalid: state.invalid("name"),
            message_invalid: state.invalid("message"),
            name_id: state.field_id("name"),
            message_id: state.field_id("message"),
            name_hint_id: state.hint_id("name"),
            message_hint_id: state.hint_id("message"),
            name_described_by: state.described_by_hint("name"),
            message_described_by: state.described_by_hint("message"),
            notice: Markup::each(state.is_refused().then_some(Notice)),
            name_error: state.error("name", error),
            message_error: state.error("message", error),
        }
    }
}
