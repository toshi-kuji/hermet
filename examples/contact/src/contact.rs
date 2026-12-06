//! The contact form: the checks of its input, the email it becomes, the limit on how many are sent, and its handler.
//!
//! The limits on the fields are the same numbers as the `maxlength` in `pages/home.html`. The browser counts UTF-16 code
//! units and this counts characters, so for the same text the browser's count is never smaller: whatever the browser lets
//! through, this accepts, and a longer text that gets past the browser is refused here.

/// The longest name, in characters
pub const NAME_MAX: usize = 100;
/// The longest message, in characters
pub const MESSAGE_MAX: usize = 2000;

/// The subject of every email: the site's own words. Nothing a visitor writes goes into the subject or an address.
pub const SUBJECT: &str = "New message from the contact form";

/// How many emails the site sends to the owner in one hour of the clock. The form answers 429 from there to the
/// hour's end.
pub const SENDS_PER_WINDOW: u32 = 20;

/// A message that passed the checks
#[derive(Debug, PartialEq)]
pub struct Contact {
    pub name: String,
    pub message: String,
}

/// Why the input was refused (the handler shows the form again with the reason, 422)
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

impl Contact {
    /// The body of the email, plain text: the name on one line (its line breaks and other control characters become
    /// spaces, so that the line stays one line), then the message as written.
    pub fn text(&self) -> String {
        let name: String = self.name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        format!("Name: {name}\n\n{}\n", self.message)
    }
}

/// `POST /`: checks the input, reserves one send in the count, sends the email to the owner, and sends the browser to
/// `/thanks` (303).
///
/// 1. Input that fails the checks is not accepted: the contact page is shown again (422) with what was sent and the
///    reason. It uses none of the allowance.
/// 2. One send is taken from the hour's number, counted in D1 by Hermet's exact limit (`Limit::exact`, with the
///    recipient as the key). At the limit nothing is taken and the answer is 429 with `Retry-After`, the seconds to
///    the end of the hour; no email is sent.
/// 3. The email is sent through the `MAIL` binding. If Cloudflare refuses it, the reason goes to the log (its `code`,
///    never the visitor's text) and the answer is 500; the place taken stays used, so a failure that repeats cannot
///    be driven without limit either.
#[cfg(target_arch = "wasm32")]
pub async fn receive(deps: hermet::Deps, _session: Option<hermet::Session>, form: hermet::FormData) -> Result<hermet::Redirect, hermet::Reject> {
    use hermet::Reject;
    use worker::wasm_bindgen::JsValue;

    let (name, message) = (form.get("name").unwrap_or_default(), form.get("message").unwrap_or_default());
    let contact = match check(Some(name), Some(message)) {
        Ok(contact) => contact,
        Err(problem) => return Err(Reject::Invalid(hermet::InvalidPage::of(&crate::pages::home::HomeView::refused(name, message, problem)))),
    };

    let bindings = deps.bindings();
    let (from, to) = (bindings.var("MAIL_FROM")?, bindings.var("MAIL_TO")?);
    // After the checks, so that input answered with 422 uses none of the number; before the send, so that the number
    // holds whatever happens to the send. Counted per recipient: the inbox is what the number protects
    deps.limit_exact(hermet::Limit::exact(crate::bindings::LIMITS, SENDS_PER_WINDOW, hermet::Per::Hour), &to).await?;

    let email = worker::SendEmailBuilder::builder(&from, &to, SUBJECT).text(&contact.text()).build();
    if let Err(error) = deps.email(crate::bindings::MAIL)?.send_with_builder(&email).await {
        let code = worker::js_sys::Reflect::get(&error, &JsValue::from("code")).ok().and_then(|c| c.as_string()).unwrap_or_else(|| "no code".to_string());
        return Err(Reject::Internal(worker::Error::RustError(format!("contact form: the email was not sent ({code})"))));
    }
    worker::console_log!("contact form: a message was sent to the owner");
    Ok(hermet::Redirect::to(hermet::LocalUrl::new("/thanks").ok_or(Reject::BadRequest)?))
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
        let html = include_str!("pages/home.html");
        assert!(html.contains(&format!("name=\"name\" value=\"{{name}}\" required maxlength=\"{NAME_MAX}\"")), "pages/home.html: the name field's maxlength");
        assert!(html.contains(&format!("name=\"message\" required maxlength=\"{MESSAGE_MAX}\"")), "pages/home.html: the message field's maxlength");
    }

    /// The visitor's text is in the body only, and a line break in the name cannot start a line of its own there
    #[test]
    fn the_email_text() {
        let contact = check(Some("Ada\r\nSubject: other"), Some("Hello\nsecond line")).unwrap();
        assert_eq!(contact.text(), "Name: Ada  Subject: other\n\nHello\nsecond line\n");
        assert!(!SUBJECT.contains(['\r', '\n']));
    }

    /// The table of Hermet's exact limit is in the migrations, as Hermet gives it
    #[test]
    fn the_migration_makes_the_table_of_the_exact_limit() {
        let migration = include_str!("../db/migrations/LIMITS/0002_hermet_limits.sql");
        assert!(migration.contains(hermet::LIMITS_TABLE_SQL.trim()), "{migration}");
    }
}
