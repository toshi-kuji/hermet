//! The contact form: its input with the rules on it, and its handler.
//!
//! The limits are the same numbers as the `maxlength` in `components/contact_form.html`. The browser counts UTF-16 code units and
//! Hermet counts characters, so for the same text the browser's count is never smaller: whatever the browser lets through,
//! this accepts, and a longer text that gets past the browser is refused here.
use hermet::Reason;

/// The longest name, in characters
pub const NAME_MAX: usize = 100;
/// The longest message, in characters
pub const MESSAGE_MAX: usize = 2000;

/// What the form sends, and what is accepted: `form.read::<ContactInput>()` reads the two fields without the spaces
/// around them and checks the rules. A field with nothing but spaces is missing.
#[derive(hermet::FormInput, Debug, PartialEq)]
pub struct ContactInput {
    #[field(required, max = 100)]
    pub name: String,
    #[field(required, max = 2000)]
    pub message: String,
}

/// The reasons in this site's words, for the two fields of the form (Hermet's own wording is kept for anything else)
pub fn wording(field: &str, reason: &Reason) -> Option<String> {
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

/// `POST /`: reads the input, logs that a message was accepted, and sends the browser to `/thanks` (303).
/// Input that does not meet the rules is not accepted: the contact page is shown again (422) with what was sent and the
/// reason under each field (`Reject::Invalid`). Nothing was saved, so there is nothing a reload could send twice. The name
/// and the message are not logged or stored.
#[cfg(target_arch = "wasm32")]
pub async fn receive(
    _ctx: hermet::context::Form,
    form: hermet::FormData,
) -> Result<hermet::Redirect, hermet::Reject> {
    if let Err(state) = form.read::<ContactInput>()? {
        let page = crate::pages::home::HomeView::with(crate::components::ContactFormView::of(
            &state.worded(wording),
        ));
        return Err(hermet::Reject::Invalid(hermet::InvalidPage::of(&page)));
    }
    worker::console_log!("contact form: a message was accepted");
    Ok(hermet::Redirect::to(
        hermet::LocalUrl::new("/thanks").ok_or(hermet::Reject::BadRequest)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hermet::FormData;

    fn read(name: &str, message: &str) -> Result<ContactInput, hermet::FormState> {
        let body: String = [("name", name), ("message", message)]
            .iter()
            .map(|(k, v)| format!("{k}={}&", v.replace(' ', "+").replace('\n', "%0A")))
            .collect();
        FormData::parse(&body)
            .unwrap()
            .read::<ContactInput>()
            .unwrap()
            .map_err(|state| state.worded(wording))
    }

    #[test]
    fn a_name_and_a_message_pass() {
        assert_eq!(
            read("  Ada  ", "Hello\n"),
            Ok(ContactInput {
                name: "Ada".into(),
                message: "Hello".into()
            })
        );
        // At the limits exactly, in characters (Japanese text counts one per character)
        assert!(read(&"あ".repeat(NAME_MAX), &"x".repeat(MESSAGE_MAX)).is_ok());
    }

    #[test]
    fn a_missing_or_blank_field_is_refused() {
        let state = read("", "Hello").unwrap_err();
        assert_eq!(
            (state.reason("name"), state.reason("message")),
            (Some(&Reason::Missing), None)
        );
        assert_eq!(
            state.message("name"),
            Some("Enter your name (spaces alone do not count).")
        );
        // Both fields are checked: each has its reason, and what was sent is kept as sent
        let state = read("   ", "  ").unwrap_err();
        assert_eq!(
            (state.reason("name"), state.reason("message")),
            (Some(&Reason::Missing), Some(&Reason::Missing))
        );
        assert_eq!(
            state.message("message"),
            Some("Enter a message (spaces alone do not count).")
        );
        assert_eq!(state.value("name"), "   ");
        // A body without the fields is the same as empty ones
        let state = FormData::parse("")
            .unwrap()
            .read::<ContactInput>()
            .unwrap()
            .unwrap_err();
        assert_eq!(
            (state.reason("name"), state.reason("message")),
            (Some(&Reason::Missing), Some(&Reason::Missing))
        );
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
        let html = include_str!("components/contact_form.html");
        assert!(
            html.contains(&format!(
                "name=\"name\" value=\"{{name}}\" required maxlength=\"{NAME_MAX}\""
            )),
            "components/contact_form.html: the name field's maxlength"
        );
        assert!(
            html.contains(&format!(
                "name=\"message\" required maxlength=\"{MESSAGE_MAX}\""
            )),
            "components/contact_form.html: the message field's maxlength"
        );
    }
}
