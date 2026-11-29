//! The Client Island of this site.

/// Client Island "x-contact-form": the contact form, with a review step added in the browser. The HTML and JS are in
/// contact_form.html; Rust holds only the view type. Its JS is a public file served from Static Assets.
///
/// Without JS the form is the plain form and is sent directly. With JS, the first submit (the button or Enter) shows what
/// was typed for review, written with `textContent`; "Edit" goes back to the fields as they were, and "Send" sends the same
/// form. Nothing reaches the server before "Send": the name and the message are sent only then, and the server's checks
/// (the Origin, `contact::check`) apply as before.
///
/// The same template is the empty form of the page and the form shown again when the server refuses the input (422,
/// `contact::receive`): then the fields hold what was sent, and the reason is under the field it is about.
pub struct ContactFormView {
    name: String,
    message: String,
    name_invalid: &'static str,
    message_invalid: &'static str,
    /// "Not sent yet", above the fields, when the input was refused
    notice: hermet::Markup,
    name_error: hermet::Markup,
    message_error: hermet::Markup,
}
hermet::template!(ContactFormView, "components/contact_form.html");

struct Notice;
hermet::template!(Notice, "components/contact_form/notice.html");

/// The reason under one field. `id` is what the field's aria-describedby names
struct FieldError {
    id: &'static str,
    message: &'static str,
}
hermet::template!(FieldError, "components/contact_form/error.html");

impl ContactFormView {
    /// The form with nothing in it
    pub fn empty() -> Self {
        Self::with(String::new(), String::new(), None)
    }

    /// The form with what was sent and why it was refused
    pub fn refused(name: &str, message: &str, problem: crate::contact::Problem) -> Self {
        Self::with(name.to_string(), message.to_string(), Some(problem))
    }

    fn with(name: String, message: String, problem: Option<crate::contact::Problem>) -> Self {
        use crate::contact::Problem;
        use hermet::Markup;
        let on_name = matches!(problem, Some(Problem::MissingName | Problem::NameTooLong));
        let on_message = matches!(problem, Some(Problem::MissingMessage | Problem::MessageTooLong));
        let reason = problem.map(Problem::message).unwrap_or_default();
        ContactFormView {
            name,
            message,
            name_invalid: if on_name { "true" } else { "false" },
            message_invalid: if on_message { "true" } else { "false" },
            notice: Markup::each(problem.map(|_| Notice)),
            name_error: Markup::each(on_name.then_some(FieldError { id: "name-error", message: reason })),
            message_error: Markup::each(on_message.then_some(FieldError { id: "message-error", message: reason })),
        }
    }
}
