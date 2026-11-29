//! The page with the empty posting form. The same HTML for every writer, so it is cached until the next
//! deploy; only writers get it (`only_for` in the manifest). The form posts to this path; for an input that fails the
//! checks the form's handler shows this page again, with the input and the reasons (422, `src/api/posting.rs`).
use hermet::{BundledPageBody, Markup, PageBody, Result, RouteParams};

use crate::components::{framed, post_form::PostForm, PageView};

pub struct PostNewView {
    form: Markup,
}
hermet::template!(PostNewView, "pages/post_new.html");

impl PageView for PostNewView {
    fn title(&self) -> String {
        "New post".to_string()
    }
}

impl PostNewView {
    /// The page around the form with an input that was not saved
    pub fn refused(input: crate::post::Input, errors: crate::post::Errors) -> PostNewView {
        PostNewView { form: Markup::of(&PostForm::refused(input, errors)) }
    }
}

pub fn page() -> BundledPageBody {
    framed(PageBody::bundled(load))
}

pub async fn load(_params: RouteParams) -> Result<Option<PostNewView>> {
    Ok(Some(PostNewView { form: Markup::of(&PostForm::empty()) }))
}
