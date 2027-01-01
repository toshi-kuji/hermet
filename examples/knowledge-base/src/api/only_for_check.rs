//! For checks, only in the build of mode local-checks (not in production): a POST API and a GET API that only the editor
//! may call (`only_for([EDITOR], …)`), a POST API for any logged-in user (`logged_in(…)`), a text and a file at a path that
//! says who gets them (the same two), and a GET API anyone may call that says how many times the handlers ran.
//! `tests/only-for.mjs` sends requests as a guest, a writer and the editor and reads the counts: a refused request must
//! leave them as they were, which shows the Gate answered without calling the handler.
//!
//! The counts are in the Worker's memory: enough for a check against one local Worker, and nothing a site should do.
use std::sync::atomic::{AtomicU32, Ordering};

use hermet::{context, ApiBody, File, FileKind, InvalidPage, Json, Reject, Text};
use serde::Serialize;

static POST_CALLS: AtomicU32 = AtomicU32::new(0);
static GET_CALLS: AtomicU32 = AtomicU32::new(0);
static LOGGED_IN_CALLS: AtomicU32 = AtomicU32::new(0);

#[derive(Serialize)]
pub struct Calls {
    post: u32,
    get: u32,
    logged_in: u32,
}

fn calls() -> Calls {
    Calls {
        post: POST_CALLS.load(Ordering::Relaxed),
        get: GET_CALLS.load(Ordering::Relaxed),
        logged_in: LOGGED_IN_CALLS.load(Ordering::Relaxed),
    }
}

/// `POST /checks/only-for/post` (editor only)
pub async fn post(_ctx: context::LoggedInApiPost, _body: ApiBody) -> Result<Json<Calls>, Reject> {
    POST_CALLS.fetch_add(1, Ordering::Relaxed);
    Ok(Json::new(calls()))
}

/// `POST /checks/logged-in/post` (any logged-in user): the user's own ID
pub async fn mine(ctx: context::LoggedInApiPost, _body: ApiBody) -> Result<Json<String>, Reject> {
    LOGGED_IN_CALLS.fetch_add(1, Ordering::Relaxed);
    Ok(Json::new(ctx.session().user.id.clone()))
}

/// `GET /checks/only-for/get` (editor only). `?none=1`: JSON whose value is `None`, `null` with 200
pub async fn get(ctx: context::LoggedInApiGet) -> Result<Text, Reject> {
    if ctx.query().get("none").is_some() {
        return Ok(Text::json(&None::<Calls>)?);
    }
    GET_CALLS.fetch_add(1, Ordering::Relaxed);
    Ok(Text::json(&calls())?)
}

/// `GET /checks/logged-in/{name}/text` (any logged-in user), `GET /checks/editor/{name}/text` (editor only): the user's own ID, the part of the path and the query's `q`, as JSON.
/// `?none=1`: `None`, a 404
pub async fn text(ctx: context::LoggedInApiGet) -> Result<Option<Text>, Reject> {
    LOGGED_IN_CALLS.fetch_add(1, Ordering::Relaxed);
    if ctx.query().get("none").is_some() {
        return Ok(None);
    }
    Ok(Some(Text::json(&(
        &ctx.session().user.id,
        ctx.params().get("name"),
        ctx.query().get("q"),
    ))?))
}

/// `GET /checks/logged-in/{name}/file` (any logged-in user), `GET /checks/editor/{name}/file` (editor only): ten bytes, so
/// that a part of them can be asked for (Range). `?none=1`: `None`, a 404
pub async fn file(ctx: context::LoggedInApiGet) -> Result<Option<File>, Reject> {
    LOGGED_IN_CALLS.fetch_add(1, Ordering::Relaxed);
    Ok(ctx
        .query()
        .get("none")
        .is_none()
        .then(|| File::bytes(FileKind::Csv, b"0123456789".to_vec())))
}

/// `GET /checks/only-for/calls` (anyone, same origin): the counts, without changing them
pub async fn count(_ctx: context::ApiGet) -> Result<Calls, Reject> {
    Ok(calls())
}

/// `POST /checks/invalid-from-api` (anyone, same origin): an API whose handler returns `Reject::Invalid` with a page, as
/// a form's handler may. An API answers data, not pages: the answer must be a bare 422 with none of the page's HTML
/// (`tests/only-for.mjs`).
pub async fn invalid(_ctx: context::ApiPost, _body: ApiBody) -> Result<Json<Calls>, Reject> {
    let mut state = <crate::post::PostInput as hermet::FormInput>::blank();
    state.refuse("form", "A reason that must not come back");
    let page = crate::pages::post_new::PostNewView::of(&state);
    Err(Reject::Invalid(InvalidPage::in_layout(
        page,
        crate::components::layout,
    )))
}
