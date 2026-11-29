//! The posting form: one template for the empty form (`/posts/new`, rendered by the Renderer: the same for every writer)
//! and for the form with an input that was not saved (rendered by the form's handler for its 422 answer,
//! `src/api/posting.rs`).
//!
//! The reasons are shown the way today's Hermet shows something only sometimes: each note is its own small template,
//! and the form gets `Markup` holding none or one of them (`Markup::each`).
use hermet::Markup;

use crate::post::{self, Errors, Reason};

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

/// The reason under one field. `id` is what the field's aria-describedby names
struct FieldError {
    id: &'static str,
    message: String,
}
hermet::template!(FieldError, "components/post_form/error.html");

fn invalid(reason: Option<Reason>) -> &'static str {
    if reason.is_some() {
        "true"
    } else {
        "false"
    }
}

fn field_error(field: &'static str, id: &'static str, reason: Option<Reason>) -> Markup {
    Markup::each(reason.map(|r| FieldError { id, message: post::message(field, r) }))
}

impl PostForm {
    /// The form with nothing in it
    pub fn empty() -> PostForm {
        PostForm::with(String::new(), String::new(), String::new(), String::new(), Errors::default())
    }

    /// The form with what was sent and why it was not saved
    pub fn refused(input: post::Input, errors: Errors) -> PostForm {
        PostForm::with(input.title, input.summary, input.body, input.tags, errors)
    }

    fn with(title: String, summary: String, body: String, tags: String, errors: Errors) -> PostForm {
        let notice = match (errors.any(), errors.form) {
            (false, _) => None,
            (true, Some(reason)) => Some(post::message("form", reason)),
            (true, None) => Some("Not saved yet. Your text is below: fix what is marked and save again.".to_string()),
        };
        PostForm {
            title,
            summary,
            body,
            tags,
            title_invalid: invalid(errors.title),
            summary_invalid: invalid(errors.summary),
            body_invalid: invalid(errors.body),
            tags_invalid: invalid(errors.tags),
            notice: Markup::each(notice.map(|message| Notice { message })),
            title_error: field_error("title", "title-error", errors.title),
            summary_error: field_error("summary", "summary-error", errors.summary),
            body_error: field_error("body", "body-error", errors.body),
            tags_error: field_error("tags", "tags-error", errors.tags),
        }
    }
}
