//! The contact page and its form. `load` takes nothing, so the page can be cached until the next deploy
//! (`.until_deploy()`). The same view is shown again, with what was sent and the reason, when the handler refuses the
//! input (422, `contact::receive`).

use crate::contact::Problem;

pub struct HomeView {
    name: String,
    message: String,
    name_invalid: &'static str,
    message_invalid: &'static str,
    /// "Not sent", above the fields, when the input was refused
    notice: hermet::Markup,
    name_error: hermet::Markup,
    message_error: hermet::Markup,
}
hermet::template!(HomeView, "pages/home.html");

struct Notice;
hermet::template!(Notice, "pages/home/notice.html");

/// The reason under one field. `id` is what the field's aria-describedby names
struct FieldError {
    id: &'static str,
    message: &'static str,
}
hermet::template!(FieldError, "pages/home/error.html");

impl HomeView {
    /// The page with an empty form
    pub fn empty() -> Self {
        Self::with(String::new(), String::new(), None)
    }

    /// The page with what was sent and why it was refused
    pub fn refused(name: &str, message: &str, problem: Problem) -> Self {
        Self::with(name.to_string(), message.to_string(), Some(problem))
    }

    fn with(name: String, message: String, problem: Option<Problem>) -> Self {
        use hermet::Markup;
        let on_name = matches!(problem, Some(Problem::MissingName | Problem::NameTooLong));
        let on_message = matches!(problem, Some(Problem::MissingMessage | Problem::MessageTooLong));
        let reason = problem.map(Problem::message).unwrap_or_default();
        HomeView {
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

#[cfg(target_arch = "wasm32")]
pub async fn load() -> hermet::Result<HomeView> {
    Ok(HomeView::empty())
}
