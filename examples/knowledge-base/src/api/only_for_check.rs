//! For checks, only in the build of mode local-checks (not in production): a POST API and a GET API that only the editor
//! may call (`.only_for([EDITOR])`), and a GET API anyone may call that says how many times the two handlers ran.
//! `tests/only-for.py` sends requests as a guest, a writer and the editor and reads the counts: a refused request must
//! leave them as they were, which shows the Gate answered without calling the handler.
//!
//! The counts are in the Worker's memory: enough for a check against one local Worker, and nothing a site should do.
use std::sync::atomic::{AtomicU32, Ordering};

use hermet::{ApiBody, Deps, GetDeps, InvalidPage, Json, Query, Reject, Session};
use serde::Serialize;

static POST_CALLS: AtomicU32 = AtomicU32::new(0);
static GET_CALLS: AtomicU32 = AtomicU32::new(0);

#[derive(Serialize)]
pub struct Calls {
    post: u32,
    get: u32,
}

fn calls() -> Calls {
    Calls { post: POST_CALLS.load(Ordering::Relaxed), get: GET_CALLS.load(Ordering::Relaxed) }
}

/// `POST /checks/only-for/post` (editor only)
pub async fn post(_deps: Deps, _session: Option<Session>, _body: ApiBody) -> Result<Json<Calls>, Reject> {
    POST_CALLS.fetch_add(1, Ordering::Relaxed);
    Ok(Json::new(calls()))
}

/// `GET /checks/only-for/get` (editor only)
pub async fn get(_deps: GetDeps, _session: Option<Session>, _query: Query) -> Result<Calls, Reject> {
    GET_CALLS.fetch_add(1, Ordering::Relaxed);
    Ok(calls())
}

/// `GET /checks/only-for/calls` (anyone, same origin): the counts, without changing them
pub async fn count(_deps: GetDeps, _session: Option<Session>, _query: Query) -> Result<Calls, Reject> {
    Ok(calls())
}

/// `POST /checks/invalid-from-api` (anyone, same origin): an API whose handler returns `Reject::Invalid` with a page, as
/// a form's handler may. An API answers data, not pages: the answer must be a bare 422 with none of the page's HTML
/// (`tests/only-for.py`).
pub async fn invalid(_deps: Deps, _session: Option<Session>, _body: ApiBody) -> Result<Json<Calls>, Reject> {
    let mut state = <crate::post::PostInput as hermet::FormInput>::blank();
    state.refuse("form", "A reason that must not come back");
    let page = crate::pages::post_new::PostNewView::of(&state);
    Err(Reject::Invalid(InvalidPage::in_layout(page, crate::components::layout)))
}
