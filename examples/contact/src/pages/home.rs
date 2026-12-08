//! The contact page and its form. `load` takes nothing, so the page can be cached until the next deploy
//! (`.until_deploy()`). The same view is shown again, with what was sent and the reason, when the handler refuses the
//! input (422, `contact::receive`).

pub struct HomeView {
    name: String,
    message: String,
    name_invalid: &'static str,
    message_invalid: &'static str,
    /// The ID of each field's reason when it has one (aria-describedby); empty otherwise
    name_described_by: String,
    message_described_by: String,
    /// "Not sent", above the fields, when the input was refused
    notice: hermet::Markup,
    name_error: hermet::Markup,
    message_error: hermet::Markup,
}
hermet::template!(HomeView, "pages/home.html");

struct Notice;
hermet::template!(Notice, "pages/home/notice.html");

/// The reason under one field. `id` is the ID Hermet gives the reason (`contact-name-error`), which the field's
/// aria-describedby names
struct FieldError {
    id: String,
    message: String,
}
hermet::template!(FieldError, "pages/home/error.html");

impl HomeView {
    /// The page with the form as `state` has it: empty for `Contact::blank()`, or with what was sent and the reasons
    pub fn of(state: &hermet::FormState) -> Self {
        let error = |id, message| FieldError { id, message };
        HomeView {
            name: state.value("name"),
            message: state.value("message"),
            name_invalid: state.invalid("name"),
            message_invalid: state.invalid("message"),
            name_described_by: state.described_by("name", ""),
            message_described_by: state.described_by("message", ""),
            notice: hermet::Markup::each(state.is_refused().then_some(Notice)),
            name_error: state.error("name", error),
            message_error: state.error("message", error),
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub async fn load() -> hermet::Result<HomeView> {
    use hermet::FormInput;
    Ok(HomeView::of(&crate::contact::Contact::blank()))
}
