//! The posting form: one template for the empty form (`/posts/new`, rendered by the Shared Renderer: the same for every writer)
//! and for the form with an input that was not saved (rendered by the form's handler for its 422 answer,
//! `src/api/posting.rs`).
//!
//! Both are a `hermet::FormState` (the values and, for a field that was refused, its reason), so the view is built one
//! way. The reason under a field is this site's small template; `state.error` gives none or one of it.
use hermet::{FormState, Markup};

pub struct PostForm {
    title: String,
    summary: String,
    body: String,
    tags: String,
    /// "true" on a field with a reason (aria-invalid), "false" otherwise
    title_invalid: &'static str,
    summary_invalid: &'static str,
    body_invalid: &'static str,
    tags_invalid: &'static str,
    /// The IDs each field's aria-describedby names: the reason's when the field has one (the tags name their hint too)
    title_described_by: String,
    summary_described_by: String,
    body_described_by: String,
    tags_described_by: String,
    /// The note above the form when it was not saved (and the reason, when it is not about one field)
    notice: Markup,
    title_error: Markup,
    summary_error: Markup,
    body_error: Markup,
    tags_error: Markup,
}
hermet::template!(PostForm, "components/post_form.html");

/// "Not saved" above the form, with what to do
struct Notice {
    message: String,
}
hermet::template!(Notice, "components/post_form/notice.html");

/// The reason under one field. `id` is the ID Hermet gives the reason (`post-title-error`), which the field's
/// aria-describedby names
struct FieldError {
    id: String,
    message: String,
}
hermet::template!(FieldError, "components/post_form/error.html");

impl PostForm {
    /// The form as `state` has it: empty for `PostInput::blank()`, or with what was sent and why it was not saved
    pub fn of(state: &FormState) -> PostForm {
        let error = |id, message| FieldError { id, message };
        // A reason about the whole form (a limit on the number of drafts) is kept under the name "form"
        let notice = match (state.is_refused(), state.message("form")) {
            (false, _) => None,
            (true, Some(reason)) => Some(reason.to_string()),
            (true, None) => Some(
                "Not saved yet. Your text is below: fix what is marked and save again.".to_string(),
            ),
        };
        PostForm {
            title: state.value("title"),
            summary: state.value("summary"),
            body: state.value("body"),
            tags: state.value("tags"),
            title_invalid: state.invalid("title"),
            summary_invalid: state.invalid("summary"),
            body_invalid: state.invalid("body"),
            tags_invalid: state.invalid("tags"),
            title_described_by: state.described_by("title", ""),
            summary_described_by: state.described_by("summary", ""),
            body_described_by: state.described_by("body", ""),
            tags_described_by: state.described_by("tags", "post-tags-hint"),
            notice: Markup::each(notice.map(|message| Notice { message })),
            title_error: state.error("title", error),
            summary_error: state.error("summary", error),
            body_error: state.error("body", error),
            tags_error: state.error("tags", error),
        }
    }
}
