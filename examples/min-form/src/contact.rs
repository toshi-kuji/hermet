//! The contact form: the checks of its input, and its handler.
//!
//! The limits are the same numbers as the `maxlength` in `components/contact_form.html`. The browser counts UTF-16 code units and this
//! counts characters, so for the same text the browser's count is never smaller: whatever the browser lets through, this
//! accepts, and a longer text that gets past the browser is refused here.

/// The longest name, in characters
pub const NAME_MAX: usize = 100;
/// The longest message, in characters
pub const MESSAGE_MAX: usize = 2000;

/// A message that passed the checks
#[derive(Debug, PartialEq)]
pub struct Contact {
    pub name: String,
    pub message: String,
}

/// Why the input was refused (logged nowhere: the handler shows the form again with the reason, 422)
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Problem {
    MissingName,
    MissingMessage,
    NameTooLong,
    MessageTooLong,
}

impl Problem {
    /// The reason as shown under the field
    pub fn message(self) -> &'static str {
        match self {
            Problem::MissingName => "Enter your name (spaces alone do not count).",
            Problem::MissingMessage => "Enter a message (spaces alone do not count).",
            Problem::NameTooLong => "The name is too long: at most 100 characters.",
            Problem::MessageTooLong => "The message is too long: at most 2000 characters.",
        }
    }
}

/// Checks a form's fields. Surrounding spaces are not counted; a field with nothing else is missing.
pub fn check(name: Option<&str>, message: Option<&str>) -> Result<Contact, Problem> {
    let name = name.unwrap_or_default().trim();
    let message = message.unwrap_or_default().trim();
    if name.is_empty() {
        return Err(Problem::MissingName);
    }
    if message.is_empty() {
        return Err(Problem::MissingMessage);
    }
    if name.chars().count() > NAME_MAX {
        return Err(Problem::NameTooLong);
    }
    if message.chars().count() > MESSAGE_MAX {
        return Err(Problem::MessageTooLong);
    }
    Ok(Contact { name: name.to_string(), message: message.to_string() })
}

/// `POST /`: checks the input, logs that a message was accepted, and sends the browser to `/thanks` (303).
/// Input that fails the checks is not accepted: the contact page is shown again (422) with what was sent and the reason
/// under the field (`Reject::Invalid`). Nothing was saved, so there is nothing a reload could send twice. The name and the
/// message are not logged or stored.
#[cfg(target_arch = "wasm32")]
pub async fn receive(_deps: hermet::Deps, _session: Option<hermet::Session>, form: hermet::FormData) -> Result<hermet::Redirect, hermet::Reject> {
    let (name, message) = (form.get("name").unwrap_or_default(), form.get("message").unwrap_or_default());
    if let Err(problem) = check(Some(name), Some(message)) {
        let page = crate::pages::home::HomeView::with(crate::components::ContactFormView::refused(name, message, problem));
        return Err(hermet::Reject::Invalid(hermet::InvalidPage::of(&page)));
    }
    worker::console_log!("contact form: a message was accepted");
    Ok(hermet::Redirect::to(hermet::LocalUrl::new("/thanks").ok_or(hermet::Reject::BadRequest)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_and_a_message_pass() {
        assert_eq!(check(Some("  Ada  "), Some("Hello\n")), Ok(Contact { name: "Ada".into(), message: "Hello".into() }));
        // At the limits exactly, in characters (Japanese text counts one per character)
        let name = "あ".repeat(NAME_MAX);
        let message = "x".repeat(MESSAGE_MAX);
        assert!(check(Some(&name), Some(&message)).is_ok());
    }

    #[test]
    fn a_missing_or_blank_field_is_refused() {
        assert_eq!(check(None, Some("Hello")), Err(Problem::MissingName));
        assert_eq!(check(Some(""), Some("Hello")), Err(Problem::MissingName));
        assert_eq!(check(Some(" \t\n"), Some("Hello")), Err(Problem::MissingName));
        assert_eq!(check(Some("Ada"), None), Err(Problem::MissingMessage));
        assert_eq!(check(Some("Ada"), Some("   ")), Err(Problem::MissingMessage));
    }

    #[test]
    fn a_field_over_its_limit_is_refused() {
        assert_eq!(check(Some(&"a".repeat(NAME_MAX + 1)), Some("Hello")), Err(Problem::NameTooLong));
        assert_eq!(check(Some("Ada"), Some(&"あ".repeat(MESSAGE_MAX + 1))), Err(Problem::MessageTooLong));
    }

    #[test]
    fn the_limits_match_the_forms_maxlength() {
        let html = include_str!("components/contact_form.html");
        assert!(html.contains(&format!("name=\"name\" value=\"{{name}}\" required maxlength=\"{NAME_MAX}\"")), "components/contact_form.html: the name field's maxlength");
        assert!(html.contains(&format!("name=\"message\" required maxlength=\"{MESSAGE_MAX}\"")), "components/contact_form.html: the message field's maxlength");
    }
}
