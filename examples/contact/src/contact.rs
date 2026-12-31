//! The contact form: its input with the rules on it, the email it becomes, the limit on how many are sent, and its handler.
//!
//! The limits on the fields are the same numbers as the `maxlength` in `pages/home.html`. The browser counts UTF-16 code
//! units and Hermet counts characters, so for the same text the browser's count is never smaller: whatever the browser lets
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

/// What the form sends, and what is accepted: `form.read::<Contact>()` reads the two fields without the spaces around
/// them and checks the rules. A field with nothing but spaces is missing. The form is named, so the IDs of its reasons
/// are its own (`contact-name-error`) on a page that has another form.
#[derive(hermet::FormInput, Debug, PartialEq)]
#[form(id = "contact")]
pub struct Contact {
    #[field(required, max = 100)]
    pub name: String,
    #[field(required, max = 2000)]
    pub message: String,
}

/// The reasons in this site's words (Hermet's own wording is kept for anything else)
pub fn wording(field: &str, reason: &hermet::Reason) -> Option<String> {
    use hermet::Reason;
    Some(match (field, reason) {
        ("name", Reason::Missing) => "Enter your name (spaces alone do not count).".to_string(),
        ("message", Reason::Missing) => "Enter a message (spaces alone do not count).".to_string(),
        ("name", Reason::TooLong { max }) => {
            format!("The name is too long: at most {max} characters.")
        }
        ("message", Reason::TooLong { max }) => {
            format!("The message is too long: at most {max} characters.")
        }
        _ => return None,
    })
}

impl Contact {
    /// The body of the email, plain text: the name on one line (its line breaks and other control characters become
    /// spaces, so that the line stays one line), then the message as written.
    pub fn text(&self) -> String {
        let name: String = self
            .name
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        format!("Name: {name}\n\n{}\n", self.message)
    }
}

/// `POST /`: checks the input, reserves one send in the count, sends the email to the owner, and sends the browser to
/// `/thanks` (303).
///
/// 1. Input that does not meet the rules is not accepted: the contact page is shown again (422) with what was sent and
///    the reason under each field. It uses none of the allowance.
/// 2. One send is taken from the hour's number, counted in D1 by Hermet's exact limit (`Limit::exact`, with the
///    recipient as the key). At the limit nothing is taken and the answer is 429 with `Retry-After`, the seconds to
///    the end of the hour; no email is sent.
/// 3. The email is sent through the `MAIL` binding. If Cloudflare refuses it, the reason goes to the log (its `code`,
///    never the visitor's text) and the answer is 500; the place taken stays used, so a failure that repeats cannot
///    be driven without limit either.
#[cfg(target_arch = "wasm32")]
pub async fn receive(
    ctx: hermet::context::Form,
    form: hermet::FormData,
) -> Result<hermet::Redirect, hermet::Reject> {
    use hermet::Reject;
    use worker::wasm_bindgen::JsValue;

    let contact = match form.read::<Contact>()? {
        Ok(contact) => contact,
        Err(state) => {
            return Err(Reject::Invalid(hermet::InvalidPage::of(
                &crate::pages::home::HomeView::of(&state.worded(wording)),
            )))
        }
    };

    let bindings = ctx.bindings();
    let (from, to) = (bindings.var("MAIL_FROM")?, bindings.var("MAIL_TO")?);
    // After the checks, so that input answered with 422 uses none of the number; before the send, so that the number
    // holds whatever happens to the send. Counted per recipient: the inbox is what the number protects
    ctx.limit_exact(
        hermet::Limit::exact(crate::bindings::LIMITS, SENDS_PER_WINDOW, hermet::Per::Hour),
        &to,
    )
    .await?;

    let email = worker::SendEmailBuilder::builder(&from, &to, SUBJECT)
        .text(&contact.text())
        .build();
    if let Err(error) = ctx
        .email(crate::bindings::MAIL)?
        .send_with_builder(&email)
        .await
    {
        let code = worker::js_sys::Reflect::get(&error, &JsValue::from("code"))
            .ok()
            .and_then(|c| c.as_string())
            .unwrap_or_else(|| "no code".to_string());
        return Err(Reject::Internal(worker::Error::RustError(format!(
            "contact form: the email was not sent ({code})"
        ))));
    }
    worker::console_log!("contact form: a message was sent to the owner");
    Ok(hermet::Redirect::to(
        hermet::LocalUrl::new("/thanks").ok_or(Reject::BadRequest)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(name: &str, message: &str) -> Result<Contact, hermet::FormState> {
        let encode = |v: &str| {
            v.replace(' ', "+")
                .replace('\r', "%0D")
                .replace('\n', "%0A")
                .replace('\t', "%09")
        };
        let body = format!("name={}&message={}", encode(name), encode(message));
        hermet::FormData::parse(&body)
            .unwrap()
            .read::<Contact>()
            .unwrap()
            .map_err(|state| state.worded(wording))
    }

    #[test]
    fn a_name_and_a_message_pass() {
        assert_eq!(
            read("  Ada  ", "Hello\n"),
            Ok(Contact {
                name: "Ada".into(),
                message: "Hello".into()
            })
        );
        // At the limits exactly, in characters (Japanese text counts one per character)
        assert!(read(&"あ".repeat(NAME_MAX), &"x".repeat(MESSAGE_MAX)).is_ok());
    }

    #[test]
    fn a_missing_or_blank_field_is_refused() {
        use hermet::Reason;
        let state = read(" \t\n", "Hello").unwrap_err();
        assert_eq!(
            (state.reason("name"), state.reason("message")),
            (Some(&Reason::Missing), None)
        );
        assert_eq!(
            state.message("name"),
            Some("Enter your name (spaces alone do not count).")
        );
        // Both fields are checked, and each reason has the form's name in its ID
        let state = read("", "   ").unwrap_err();
        assert_eq!(
            (state.message("name").is_some(), state.message("message")),
            (true, Some("Enter a message (spaces alone do not count)."))
        );
        assert_eq!(state.error_id("message"), "contact-message-error");
    }

    #[test]
    fn a_field_over_its_limit_is_refused() {
        let state = read(&"a".repeat(NAME_MAX + 1), "Hello").unwrap_err();
        assert_eq!(
            state.message("name"),
            Some("The name is too long: at most 100 characters.")
        );
        let state = read("Ada", &"あ".repeat(MESSAGE_MAX + 1)).unwrap_err();
        assert_eq!(
            state.message("message"),
            Some("The message is too long: at most 2000 characters.")
        );
    }

    #[test]
    fn the_limits_match_the_rules_and_the_forms_maxlength() {
        let rules = include_str!("contact.rs");
        assert!(
            rules.contains(&format!(
                "#[field(required, max = {NAME_MAX})]\n    pub name"
            )) && rules.contains(&format!(
                "#[field(required, max = {MESSAGE_MAX})]\n    pub message"
            ))
        );
        let html = include_str!("pages/home.html");
        assert!(
            html.contains(&format!(
                "name=\"name\" value=\"{{name}}\" required maxlength=\"{NAME_MAX}\""
            )),
            "pages/home.html: the name field's maxlength"
        );
        assert!(
            html.contains(&format!(
                "name=\"message\" required maxlength=\"{MESSAGE_MAX}\""
            )),
            "pages/home.html: the message field's maxlength"
        );
    }

    /// The visitor's text is in the body only, and a line break in the name cannot start a line of its own there
    #[test]
    fn the_email_text() {
        // (Hermet reads a line end as \n, so the two characters a browser sends for one are one here)
        let contact = read("Ada\r\nSubject: other", "Hello\nsecond line").unwrap();
        assert_eq!(
            contact.text(),
            "Name: Ada Subject: other\n\nHello\nsecond line\n"
        );
        assert!(!SUBJECT.contains(['\r', '\n']));
    }

    /// The table of Hermet's exact limit is in the migrations, as Hermet gives it
    #[test]
    fn the_migration_makes_the_table_of_the_exact_limit() {
        let migration = include_str!("../db/migrations/LIMITS/0002_hermet_limits.sql");
        assert!(
            migration.contains(hermet::LIMITS_TABLE_SQL.trim()),
            "{migration}"
        );
    }
}
