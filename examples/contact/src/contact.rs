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

/// The length of one time window of the count, in seconds (one hour)
pub const WINDOW_SECONDS: u64 = 3600;
/// How many emails the site sends to the owner in one window. The form answers 429 from there to the window's end.
pub const SENDS_PER_WINDOW: u32 = 20;

/// Reserves one send in the window's row, in one statement. A row comes back when the send was reserved. At the limit
/// the `WHERE` leaves the row as it is: nothing comes back and nothing is written, so requests past the limit do not
/// become writes. ?1 the recipient, ?2 the window's number, ?3 the limit.
pub const RESERVE: &str = "INSERT INTO sends (recipient, window, count) VALUES (?1, ?2, 1) \
ON CONFLICT (recipient, window) DO UPDATE SET count = count + 1 WHERE count < ?3 RETURNING count";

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

/// The number of the window `now` (Unix seconds) is in.
pub fn window(now: u64) -> u64 {
    now / WINDOW_SECONDS
}

/// The seconds from `now` (Unix seconds) to the end of its window: the `Retry-After` of the 429. At least 1.
pub fn seconds_left(now: u64) -> u32 {
    (WINDOW_SECONDS - now % WINDOW_SECONDS) as u32
}

/// The oldest window whose row is kept at `now`: the one before the current window. Older rows are removed.
pub fn oldest_kept(now: u64) -> u64 {
    window(now).saturating_sub(1)
}

/// One row of `RESERVE`'s answer
#[cfg(target_arch = "wasm32")]
#[derive(serde::Deserialize)]
struct Reserved {
    #[allow(dead_code)]
    count: u32,
}

/// `POST /`: checks the input, reserves one send in the count, sends the email to the owner, and sends the browser to
/// `/thanks` (303).
///
/// 1. Input that fails the checks is not accepted: the contact page is shown again (422) with what was sent and the
///    reason. It uses none of the allowance.
/// 2. One send is reserved in D1 (`RESERVE`). At the limit nothing is reserved and the answer is 429 with `Retry-After`,
///    the seconds to the end of the window; no email is sent.
/// 3. The email is sent through the `MAIL` binding. If Cloudflare refuses it, the reason goes to the log (its `code`,
///    never the visitor's text) and the answer is 500; the reserved send stays used, so a failure that repeats cannot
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
    let now = worker::Date::now().as_millis() / 1000;
    let db = bindings.d1(crate::bindings::LIMITS)?;
    // The window's number is far below 2^53, so it is exact as a JS number
    let reserved: Vec<Reserved> = db.prepare(RESERVE).bind(&[JsValue::from(to.as_str()), JsValue::from(window(now) as f64), JsValue::from(SENDS_PER_WINDOW)])?.all().await?.results()?;
    if reserved.is_empty() {
        return Err(Reject::RetryAfter(seconds_left(now)));
    }
    // Rows of windows long over are of no use. The window before this one is kept: a request that read the clock just
    // before the hour may reserve in it after this runs, and without its row that reservation would start a new count
    // of 1 in a window whose allowance was already used. If this fails, the next send removes them
    let _ = db.prepare("DELETE FROM sends WHERE window < ?1").bind(&[JsValue::from(oldest_kept(now) as f64)])?.run().await;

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

    #[test]
    fn the_window_and_the_seconds_left_in_it() {
        assert_eq!((window(0), window(3599), window(3600)), (0, 0, 1));
        assert_eq!((seconds_left(0), seconds_left(1), seconds_left(3599), seconds_left(3600)), (3600, 3599, 1, 3600));
    }

    /// A request that read the clock in the last second of a window still finds that window's row after the hour
    #[test]
    fn the_window_just_over_keeps_its_row() {
        let (before, after) = (2 * WINDOW_SECONDS - 1, 2 * WINDOW_SECONDS);
        assert!(oldest_kept(after) <= window(before));
        assert_eq!((oldest_kept(0), oldest_kept(after), oldest_kept(3 * WINDOW_SECONDS)), (0, 1, 2));
    }

    /// The statement and the table of the migration name the same columns
    #[test]
    fn the_reservation_matches_the_table() {
        let table = include_str!("../db/migrations/LIMITS/0001_sends.sql");
        assert!(table.contains("PRIMARY KEY (recipient, window)") && RESERVE.contains("ON CONFLICT (recipient, window)"));
        assert!(RESERVE.contains("WHERE count < ?3 RETURNING count"));
    }
}
