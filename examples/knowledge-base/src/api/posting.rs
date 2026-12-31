//! `POST /posts/new`: saves a post, or shows the form again with what was sent and the reasons (stage 2, first half).
//!
//! An input with a reason against it is not saved, so the handler answers with the page itself (422, `Reject::Invalid`):
//! the posting page in the site's layout, the form holding the author's text and the reasons. Nothing is kept anywhere
//! for it. Only an input that passes becomes a row of `posts`, and then the answer is a 303.
//!
//! - The author is the session's user, never anything in the request. Only a writer reaches the handler (the form is
//!   `only_for([WRITER])`: the Gate sends a guest to log in and answers a sample author or the editor 403).
//! - A saved post is submitted for review at once (there is no separate "send for review" step yet).
//! - The limits on the number of drafts are checked by the same statement that inserts the draft, so two forms sent at
//!   once cannot both pass a check made before either insert.
use hermet::{context, FormData, InvalidPage, LocalUrl, Redirect, Reject};
use serde::Deserialize;
use worker::wasm_bindgen::JsValue;

use crate::{
    api::posts::DB,
    post::{self, PostInput},
    session::NAME,
};

/// The posting page again, with the input and why it was not saved
fn refused(state: hermet::FormState) -> Reject {
    Reject::Invalid(InvalidPage::in_layout(
        crate::pages::post_new::PostNewView::of(&state),
        crate::components::layout,
    ))
}

fn to(path: &str) -> Redirect {
    Redirect::to(LocalUrl::new(path).expect("a same-site path"))
}

#[derive(Deserialize)]
struct Saved {
    saved: u32,
    own: u32,
}

pub async fn save(ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
    // The Gate let only a writer through (only_for); a session is always there
    let session = ctx.session().ok_or(Reject::Login)?;
    let author = session.user.id.as_str();
    let name = session.value(NAME).unwrap_or(author);
    // The declared rules (the three texts), then the site's own check of the tags: every reason is shown at once
    let (input, mut state) = match form.read::<PostInput>()? {
        Ok(input) => (Some(input), form.state::<PostInput>()),
        Err(state) => (None, state.worded(post::wording)),
    };
    if let Some(reason) = post::tags_refused(form.get("tags").unwrap_or_default()) {
        state.refuse("tags", reason);
    }
    let Some(draft) = input.filter(|_| !state.is_refused()).map(PostInput::draft) else {
        return Err(refused(state));
    };
    // The ID is made here so the statements after the insert can ask "did that row go in?" by it
    let id = draft_id()?;
    let db = ctx.bindings().d1(DB)?;
    let results = db
        .batch(vec![
            // The insert happens only while both counts are under their limits: the check and the insert are one write
            db.prepare(format!(
                "INSERT INTO posts (id, author, title, status, slug, updated_at, summary, body, tags, author_name) \
                 SELECT ?1, ?2, ?3, 'submitted', NULL, date('now'), ?4, ?5, ?6, ?7 \
                 WHERE (SELECT COUNT(*) FROM posts WHERE author = ?2 AND status <> 'published') < {} \
                   AND (SELECT COUNT(*) FROM posts WHERE status <> 'published') < {}",
                post::OWN_DRAFTS_MAX,
                post::ALL_DRAFTS_MAX
            ))
            .bind(&[JsValue::from(id), author.into(), draft.title.as_str().into(), draft.summary.as_str().into(), draft.body.as_str().into(), draft.tags.as_str().into(), name.into()])?,
            db.prepare("SELECT (SELECT COUNT(*) FROM posts WHERE id = ?2 AND author = ?1) AS saved, (SELECT COUNT(*) FROM posts WHERE author = ?1 AND status <> 'published') AS own")
                .bind(&[author.into(), JsValue::from(id)])?,
        ])
        .await?;
    let outcome: Saved = results
        .last()
        .and_then(|r| r.results::<Saved>().ok())
        .and_then(|mut rows| rows.pop())
        .ok_or_else(|| worker::Error::RustError("no result for the save".into()))?;
    if outcome.saved == 1 {
        return Ok(to("/posts/saved"));
    }
    // A limit stopped it: the form again, with that reason above it (kept under a name that is no field)
    state.refuse("form", post::limit_message(outcome.own));
    Err(refused(state))
}

/// A draft's ID: 53 random bits (a whole number a JS number holds exactly), from Web Crypto
fn draft_id() -> Result<f64, Reject> {
    use worker::js_sys::{Function, Object, Reflect, Uint8Array};
    use worker::wasm_bindgen::JsCast;
    let fail = || {
        Reject::Internal(worker::Error::RustError(
            "crypto.getRandomValues is not available".into(),
        ))
    };
    let crypto = Reflect::get(&worker::js_sys::global(), &"crypto".into()).map_err(|_| fail())?;
    let get = Reflect::get(&crypto, &"getRandomValues".into())
        .ok()
        .and_then(|f| f.dyn_into::<Function>().ok())
        .ok_or_else(fail)?;
    let bytes = Uint8Array::new_with_length(8);
    get.call1(&crypto.unchecked_into::<Object>(), &bytes)
        .map_err(|_| fail())?;
    let n = bytes
        .to_vec()
        .iter()
        .fold(0u64, |n, b| (n << 8) | u64::from(*b))
        & ((1u64 << 53) - 1);
    Ok(n.max(1_000_000) as f64)
}
