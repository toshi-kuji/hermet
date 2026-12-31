//! The demo login and logout. Not real authentication (you only enter a name). Hermet creates the session.
//!
//! Who a session is matters: drafts belong to it. The name is only shown. The session's user ID is 128
//! random bits made here at login, so two browsers that enter the same name are two authors, and knowing a name gives
//! nothing. The sample names (alice, bob, carol) keep their fixed IDs, for the sample posts, and are read-only.
//! A session cannot be returned to after it ends (log out, or 7 days): this is a demo, with no account behind it.
use hermet::{context, Deps, FormData, InvalidPage, LocalUrl, Redirect, Reject, User};

use crate::{members::WRITER, session::valid_name};

/// `POST /login` (name, next) → starts a session and redirects 303 to the original page (next, a same-site path).
pub async fn login(ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
    let next_param = form.get("next").and_then(LocalUrl::new);
    let raw_name = form.get("name").unwrap_or_default();
    let name = raw_name.trim();
    if !valid_name(name) {
        return Err(Reject::Invalid(InvalidPage::in_layout(
            crate::pages::login::LoginView::invalid(raw_name, next_param.as_ref()),
            crate::components::layout,
        )));
    }
    let next = next_param.unwrap_or_else(|| LocalUrl::new("/").expect("a same-site path"));
    let cookie = start(&ctx, name).await?;
    Ok(Redirect::to(next).set_cookie(cookie))
}

async fn start(deps: &Deps, name: &str) -> Result<hermet::Cookie, Reject> {
    use crate::{
        members::DEMO,
        session::{NAME, SAMPLE_AUTHORS},
    };
    if SAMPLE_AUTHORS.contains(&name) {
        return deps
            .sessions()
            .start(
                User {
                    id: name.to_string(),
                },
                DEMO,
                &[(NAME, name)],
            )
            .await;
    }
    // The editor: the name the Secret EDITOR_NAME holds (not in the code or the README). The demo login takes only a
    // name, so whoever knows it is the editor: good enough for a demo, not for a real site.
    // Store the fixed label rather than the secret itself so it is never written to KV or shown in the header.
    if deps
        .bindings()
        .secret("EDITOR_NAME")
        .ok()
        .is_some_and(|editor| crate::session::matches_editor(&editor, name))
    {
        return deps
            .sessions()
            .start(
                User {
                    id: "editor".to_string(),
                },
                crate::members::EDITOR,
                crate::session::EDITOR_SESSION_VALUES,
            )
            .await;
    }
    deps.sessions()
        .start(User { id: author_id()? }, WRITER, &[(NAME, name)])
        .await
}

/// An author ID: `w-` and 128 random bits in hex (Web Crypto `getRandomValues`). The prefix keeps it apart from any name
/// a sample author could have (names have no ID of this length, and the login never takes an ID from the request).
fn author_id() -> Result<String, Reject> {
    use worker::js_sys::{Function, Object, Reflect, Uint8Array};
    use worker::wasm_bindgen::JsCast;
    let fail = |what: &str| {
        Reject::Internal(worker::Error::RustError(format!(
            "crypto.getRandomValues: {what}"
        )))
    };
    let crypto =
        Reflect::get(&worker::js_sys::global(), &"crypto".into()).map_err(|_| fail("no crypto"))?;
    let get = Reflect::get(&crypto, &"getRandomValues".into())
        .ok()
        .and_then(|f| f.dyn_into::<Function>().ok())
        .ok_or_else(|| fail("not a function"))?;
    let bytes = Uint8Array::new_with_length(16);
    get.call1(&crypto.unchecked_into::<Object>(), &bytes)
        .map_err(|_| fail("the call failed"))?;
    Ok(format!(
        "w-{}",
        bytes
            .to_vec()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    ))
}

/// `POST /logout` → ends the session and redirects 303 to the list.
pub async fn logout(ctx: context::Form, _form: FormData) -> Result<Redirect, Reject> {
    let cookie = ctx.sessions().end().await?;
    Ok(Redirect::to(LocalUrl::new("/").expect("a same-site path")).set_cookie(cookie))
}
